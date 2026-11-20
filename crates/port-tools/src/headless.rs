// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A reusable, read-only headless skirmish scenario over a Zero Hour
//! installation.
//!
//! The setup is the stock-map gate's: the engine's startup INIs, the
//! standard skirmish scripts, a two-slot America skirmish, the replay
//! observer, `VICTORY_NOBUILDINGS`, object placement, each occupied slot's
//! starting network buildings and units, the initial partition update and
//! `PlayerList::newMap`. The caller's callback runs at the start of each
//! requested frame, before `frame::update_objects`.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::ini::{engine_ini_crc, ini_directory_files, LoadType};
use oxide_hour_formats::vfs::{find_archives, FileSystem, GameProfile};
use oxide_hour_logic::ai_player;
use oxide_hour_logic::art::{time_and_weather, ArtLibrary};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_list::CommandList;
use oxide_hour_logic::frame::{update_frame, update_objects, FrameHooks, LogicCrc};
use oxide_hour_logic::game_logic::{
    add_replay_observer, place_map_objects, prepare_skirmish_game_sides, PlacementOptions,
};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::network_start::{place_network_buildings_for_player, NetworkStartSlot};
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::partition::{self, PartitionManager};
use oxide_hour_logic::player::{NewGameContext, PlayerList, VICTORY_NOBUILDINGS};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::terrain_logic::TerrainLogic;
use oxide_hour_map::terrain_logic::Waypoint;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

/// The game and optional base-game directories of an installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPaths {
    pub game: PathBuf,
    pub base: Option<PathBuf>,
    /// The content set laid over the installation; stock by default.
    pub profile: GameProfile,
}

impl InstallPaths {
    /// A pair of install directories, in the order `FileSystem::open` takes.
    pub fn new(game: impl Into<PathBuf>, base: Option<PathBuf>) -> Self {
        Self {
            game: game.into(),
            base,
            profile: GameProfile::Stock,
        }
    }

    pub fn with_profile(mut self, profile: GameProfile) -> Self {
        self.profile = profile;
        self
    }

    /// The installation's file system under [`InstallPaths::profile`].
    pub fn open_file_system(&self) -> io::Result<FileSystem> {
        self.profile.open(&self.game, self.base.as_deref())
    }

    /// The pair named by `OXIDE_HOUR_INSTALL` and the optional
    /// `OXIDE_HOUR_BASE_INSTALL`, with the profile from [`profile_from_env`].
    /// A content pack needs no installation.
    pub fn from_env() -> io::Result<Self> {
        let profile = profile_from_env()?;
        let game = match (env_path("OXIDE_HOUR_INSTALL"), &profile) {
            (Some(game), _) => game,
            (None, GameProfile::Pack(_) | GameProfile::PackStock(_)) => PathBuf::new(),
            (None, _) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "OXIDE_HOUR_INSTALL is not set to a Zero Hour 1.04 directory",
                ))
            }
        };
        Ok(Self {
            game,
            base: env_path("OXIDE_HOUR_BASE_INSTALL"),
            profile,
        })
    }
}

/// The content set to run, first match wins:
/// 1. `OXIDE_HOUR_PACK=<file>`: a content pack;
/// 2. `OXIDE_HOUR_PROFILE` (`stock`, `mod`, `shockwave`,
///    `shockwave+classic`, `pack:<file>`) over `OXIDE_HOUR_MOD_DIR`;
/// 3. `OXIDE_HOUR_MOD_DIR` alone: ShockWave when it holds its launcher's
///    file map, otherwise a plain mod;
/// 4. [`executable_pack`]: a pack beside or inside the running program;
/// 5. stock.
pub fn profile_from_env() -> io::Result<GameProfile> {
    if let Some(pack) = env_path("OXIDE_HOUR_PACK") {
        return Ok(GameProfile::Pack(pack));
    }
    let mod_dir = env_path("OXIDE_HOUR_MOD_DIR");
    if let Some(name) = oxide_hour_core::env::var("OXIDE_HOUR_PROFILE")
        .ok()
        .filter(|v| !v.is_empty())
    {
        return GameProfile::from_name(&name, mod_dir)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e));
    }
    if let Some(dir) = mod_dir {
        return Ok(GameProfile::detect(dir));
    }
    Ok(std::env::current_exe()
        .ok()
        .and_then(|exe| executable_pack(&exe))
        .map_or(GameProfile::Stock, GameProfile::Pack))
}

/// The single-executable layout: `<exe>.idpk` beside the program (with
/// any `.exe` extension replaced) overrides a pack appended to the
/// program itself, found by its tail.
pub fn executable_pack(exe: &Path) -> Option<PathBuf> {
    let beside = exe.with_extension("idpk");
    if beside.is_file() {
        return Some(beside);
    }
    let mut file = std::fs::File::open(exe).ok()?;
    match oxide_hour_formats::vfs::find_pack_start(&mut file) {
        Ok(Some(_)) => Some(exe.to_path_buf()),
        _ => None,
    }
}

/// When the program carries a content pack cut short (no `<exe>.idpk`
/// beside it, and [`executable_pack`] finds none): where it starts and how
/// long the program is against how long it should be.
pub fn executable_pack_truncated(exe: &Path) -> Option<oxide_hour_formats::vfs::TruncatedPack> {
    if exe.with_extension("idpk").is_file() {
        return None;
    }
    let mut file = std::fs::File::open(exe).ok()?;
    oxide_hour_formats::vfs::find_truncated_pack(&mut file)
        .ok()
        .flatten()
}

fn env_path(name: &str) -> Option<PathBuf> {
    oxide_hour_core::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The map a run should load when the caller did not name one.
fn requested_map(requested: Option<&str>) -> (String, Option<String>) {
    match requested {
        Some(name) => (name.to_owned(), None),
        None => match oxide_hour_core::env::var("OXIDE_HOUR_MAP") {
            Ok(name) => (name.clone(), Some(name)),
            Err(_) => ("Tournament Desert".to_owned(), None),
        },
    }
}

/// One archive's entry names, in the archive's own order.
///
/// The index is separate from the archive file so callers can build one
/// synthetically without a BIG archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveIndex {
    pub path: PathBuf,
    pub entries: Vec<String>,
}

impl ArchiveIndex {
    pub fn new(path: impl Into<PathBuf>, entries: Vec<String>) -> Self {
        Self {
            path: path.into(),
            entries,
        }
    }
}

fn archive_paths(paths: &InstallPaths) -> io::Result<Vec<PathBuf>> {
    if paths.profile != GameProfile::Stock
        && !matches!(
            paths.profile,
            GameProfile::Pack(_) | GameProfile::PackStock(_)
        )
    {
        // The mounted order already merges the mod into the game directory.
        let fs = paths.open_file_system()?;
        return Ok(fs.archives().map(Path::to_path_buf).collect());
    }
    // `Win32BIGFileSystem::init` loads the Zero Hour directory's archives
    // first, then the base game's (`reference/ea-BIGFileSystem.cpp:61,73`);
    // each directory's `getFileListInDirectory` is in `_stricmp` order, and
    // earlier archives win (`reference/ea-ArchiveFileSystem.cpp:162-168`).
    // Do not sort across the two roots: that would reverse the engine's
    // game-before-base precedence.
    let mut archive_paths = find_archives(&paths.game)?;
    if let Some(base) = &paths.base {
        archive_paths.extend(find_archives(base)?);
    }
    let mut seen = HashSet::new();
    archive_paths.retain(|path| seen.insert(path.clone()));
    Ok(archive_paths)
}

/// The archive names the engine would load: the game directory's archives
/// in `_stricmp` order, then the base game's, with duplicate paths kept once.
pub fn archive_index(paths: &InstallPaths) -> io::Result<Vec<ArchiveIndex>> {
    if let GameProfile::Pack(_) | GameProfile::PackStock(_) = paths.profile {
        let fs = paths.open_file_system()?;
        return Ok(fs
            .archives()
            .enumerate()
            .map(|(i, path)| ArchiveIndex {
                path: path.to_path_buf(),
                entries: fs
                    .archive_entries(i)
                    .iter()
                    .map(|entry| entry.escaped_name())
                    .collect(),
            })
            .collect());
    }
    let mut index = Vec::new();
    for path in archive_paths(paths)? {
        let archive = Archive::open(std::fs::File::open(&path)?)?;
        index.push(ArchiveIndex {
            path,
            entries: archive
                .entries()
                .iter()
                .map(|entry| entry.escaped_name())
                .collect(),
        });
    }
    Ok(index)
}

/// `StockMapIndex`'s display spelling: the archive's escaped name with its
/// escaped separators restored. The map gate displays `Tournament Desert`
/// with single separators.
fn display_name(name: &str) -> String {
    name.replace("\\\\", "\\")
}

fn is_map_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".map")
}

/// Every `.map` entry in the index: case-insensitively sorted and
/// deduplicated, keeping the spelling of the first archive that has it.
pub fn stock_maps_in(index: &[ArchiveIndex]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for archive in index {
        for entry in &archive.entries {
            let name = display_name(entry);
            if !is_map_name(&name) {
                continue;
            }
            if seen.insert(name.to_ascii_lowercase()) {
                names.push(name);
            }
        }
    }
    names.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    names
}

/// Every stock `.map` the installation's archives contain, sorted and
/// deduplicated.
pub fn stock_maps(paths: &InstallPaths) -> io::Result<Vec<String>> {
    Ok(stock_maps_in(&archive_index(paths)?))
}

/// The first `.map` whose name contains `requested` case-insensitively.
///
/// `None` uses `OXIDE_HOUR_MAP`, or `Tournament Desert` when that is unset.
/// Archives are searched in engine load order: the game directory's, then the
/// base game's. The returned name is the archive's display spelling and the
/// bytes are the decompressed chunk file.
pub fn find_stock_map(
    paths: &InstallPaths,
    requested: Option<&str>,
) -> io::Result<(String, Vec<u8>)> {
    if let GameProfile::Pack(_) | GameProfile::PackStock(_) = paths.profile {
        return find_pack_map(paths, requested);
    }
    // The gate opens one archive at a time and returns on the first usable
    // match, so a later unreadable archive does not hide an earlier map.
    for path in archive_paths(paths)? {
        let archive = Archive::open(std::fs::File::open(&path)?)?;
        let one = [ArchiveIndex {
            path,
            entries: archive
                .entries()
                .iter()
                .map(|entry| entry.escaped_name())
                .collect(),
        }];
        match find_stock_map_in(&one, requested, &paths.game) {
            Ok(found) => return Ok(found),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
    find_stock_map_in(&[], requested, &paths.game)
}

/// [`find_stock_map`] over a content pack's archives, in the same order and
/// with the same first-usable-match rule.
fn find_pack_map(paths: &InstallPaths, requested: Option<&str>) -> io::Result<(String, Vec<u8>)> {
    let mut fs = paths.open_file_system()?;
    let (wanted_name, from_env) = requested_map(requested);
    let wanted = wanted_name.to_ascii_lowercase();
    for archive in 0..fs.archives().count() {
        let names: Vec<String> = fs
            .archive_entries(archive)
            .iter()
            .map(|entry| display_name(&entry.escaped_name()))
            .collect();
        for (entry, name) in names.into_iter().enumerate() {
            let lower = name.to_ascii_lowercase();
            if !lower.ends_with(".map") || !lower.contains(&wanted) {
                continue;
            }
            let mut stored = Vec::new();
            fs.copy_archive_entry(archive, entry, &mut stored)?;
            if let Ok(bytes) = read_chunk_file(stored) {
                return Ok((name, bytes));
            }
        }
    }
    let mut message = format!("no stock map matching {wanted_name:?} in the content pack");
    if let Some(from_env) = from_env {
        message.push_str(&format!(" (OXIDE_HOUR_MAP={from_env})"));
    }
    Err(io::Error::new(io::ErrorKind::NotFound, message))
}

/// [`find_stock_map`] over an already-built archive index. An empty index is
/// the non-install case: the search reports the missing map without touching
/// the filesystem.
pub fn find_stock_map_in(
    index: &[ArchiveIndex],
    requested: Option<&str>,
    search_root: &Path,
) -> io::Result<(String, Vec<u8>)> {
    let (requested, from_env) = requested_map(requested);
    let wanted = requested.to_ascii_lowercase();
    for archive in index {
        let mut opened: Option<Archive<std::fs::File>> = None;
        for (entry, raw_name) in archive.entries.iter().enumerate() {
            let name = display_name(raw_name);
            let lower = name.to_ascii_lowercase();
            if !lower.ends_with(".map") || !lower.contains(&wanted) {
                continue;
            }
            if opened.is_none() {
                opened = Some(Archive::open(std::fs::File::open(&archive.path)?)?);
            }
            let mut stored = Vec::new();
            opened
                .as_mut()
                .expect("the archive was opened above")
                .copy_stored(entry, &mut stored)?;
            // A non-map chunk file is not a usable map, as in the gate.
            if let Ok(bytes) = read_chunk_file(stored) {
                return Ok((name, bytes));
            }
        }
    }
    let mut message = format!(
        "no stock map matching {requested:?} in {}",
        search_root.display()
    );
    if let Some(from_env) = from_env {
        message.push_str(&format!(" (OXIDE_HOUR_MAP={from_env})"));
    }
    Err(io::Error::new(io::ErrorKind::NotFound, message))
}

fn ini_error(name: &[u8], error: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {error}", String::from_utf8_lossy(name)),
    )
}

/// `ImageCollection::load(512)`: the stock mapped images
/// (`reference/ea-Image.cpp:231-259`). The user-data images are not loaded:
/// the replay path has no user INI tree.
fn load_mapped_images(fs: &mut FileSystem, data: &mut GameData) -> io::Result<()> {
    let mut files = ini_directory_files(fs, b"Data\\INI\\MappedImages\\TextureSize_512")?;
    files.extend(ini_directory_files(
        fs,
        b"Data\\INI\\MappedImages\\HandCreated",
    )?);
    for name in files {
        let mut bytes = Vec::new();
        if fs.copy(&name, &mut bytes)?.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("cannot open {}", String::from_utf8_lossy(&name)),
            ));
        }
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .map_err(|error| ini_error(&name, error))?;
    }
    Ok(())
}

/// The engine's startup game data: every file of the INI CRC in its order,
/// with the upgrade center initialized before `Default\Upgrade.ini`, then
/// the stock command button and command set overrides.
pub fn load_game_data(fs: &mut FileSystem) -> io::Result<GameData> {
    let mut data = GameData::default();
    for name in engine_ini_crc(fs)?.files {
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\Upgrade.ini") {
            data.init_upgrade_center();
        }
        // `GameEngine::init` creates TheFunctionLexicon and TheModuleFactory
        // after the stores through Roads and before TheRankInfoStore
        // (`reference/ea-GameEngine.cpp:446-448`). Those code registrations
        // own keys 97-605; without them `Rank.ini` and every later store
        // shift down and the upgrade keys are wrong.
        if name.eq_ignore_ascii_case(b"Data\\INI\\Rank.ini") {
            oxide_hour_data::startup_keys::register_startup_keys(&mut data.name_keys);
        }
        // `TheGameClient` loads the mapped images after `TheUpgradeCenter`
        // and before `TheAI` and `TheCrateSystem`
        // (`reference/ea-GameEngine.cpp:492-494`).
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\AIData.ini") {
            load_mapped_images(fs, &mut data)?;
        }
        let mut bytes = Vec::new();
        if fs.copy(&name, &mut bytes)?.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("cannot open {}", String::from_utf8_lossy(&name)),
            ));
        }
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .map_err(|error| ini_error(&name, error))?;
    }
    for name in [
        &b"Data\\INI\\Default\\CommandButton.ini"[..],
        b"Data\\INI\\CommandButton.ini",
        b"Data\\INI\\CommandSet.ini",
        // `ChallengeGenerals::init` at client startup
        // (`reference/ea-ChallengeGenerals.cpp:60-65`): which generals are
        // enabled decides `populateRandomSideAndColor`'s eligible factions.
        b"Data\\INI\\ChallengeMode.ini",
    ] {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes)?.is_some() {
            data.load_ini(&bytes, LoadType::Overwrite, None)
                .map_err(|error| ini_error(name, error))?;
        }
    }
    // `SpecialPowerModule::createViewObject` reads
    // `TheGlobalData->m_specialPowerViewObjectName`, GameData.ini's
    // `SpecialPowerViewObject` (`reference/ea-SpecialPowerModule.cpp:
    // 486-520`); the logic crate reads the published copy.
    oxide_hour_logic::special_power::set_special_power_view_object_name(
        &data.global_data.special_power_view_object_name,
    );
    // `AudioManager::init`'s event infos, which a script's logical sounds
    // draw from the logic random stream by. They are read into a store of
    // their own so the logic's stores and name keys are as before.
    let mut audio = GameData::default();
    for name in AUDIO_INIS {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes)?.is_some() {
            audio
                .load_ini(&bytes, LoadType::Overwrite, None)
                .map_err(|error| ini_error(name, error))?;
        }
    }
    data.audio = audio.audio;
    Ok(data)
}

/// The INI files `AudioManager::init` loads, in order.
const AUDIO_INIS: [&[u8]; 10] = [
    b"Data\\INI\\AudioSettings.ini",
    b"Data\\INI\\Default\\Music.ini",
    b"Data\\INI\\Music.ini",
    b"Data\\INI\\Default\\SoundEffects.ini",
    b"Data\\INI\\SoundEffects.ini",
    b"Data\\INI\\Default\\Speech.ini",
    b"Data\\INI\\Speech.ini",
    b"Data\\INI\\Default\\Voice.ini",
    b"Data\\INI\\Voice.ini",
    b"Data\\INI\\MiscAudio.ini",
];

/// What to run: a stock map (or the environment's fallback), the logic
/// random seed, a warmup frame count and the number of callback frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioOptions {
    pub map: Option<String>,
    pub seed: u32,
    pub start_frame: u32,
    pub frames: u32,
}

impl Default for ScenarioOptions {
    fn default() -> Self {
        Self {
            map: None,
            seed: 0,
            start_frame: 0,
            frames: 1,
        }
    }
}

/// The state after a scenario: the map's display name, the created object
/// slots, the player count, the callback frames attempted, and the first
/// `update_objects` stop (frame and error), if the scenario stopped.
#[derive(Debug)]
pub struct ScenarioSummary {
    pub map_name: String,
    pub object_count: usize,
    pub player_count: usize,
    pub frames_run: u32,
    pub stop: Option<(u32, io::Error)>,
}

fn set_text(keys: &mut NameKeyGenerator, dict: &mut Dict, name: &[u8], value: &[u8]) {
    dict.set(
        keys.name_to_key(name),
        DictValue::AsciiString(value.to_vec()),
    );
}

/// One occupied skirmish slot's dictionary, as `startNewGame` builds it.
#[allow(clippy::too_many_arguments)]
fn slot(
    keys: &mut NameKeyGenerator,
    data: &GameData,
    index: usize,
    name: &[u8],
    human: bool,
    enemy: &[u8],
    color: usize,
    seat: &Seat,
) -> io::Result<Dict> {
    let mut dict = Dict::default();
    set_text(keys, &mut dict, b"playerName", name);
    set_text(keys, &mut dict, b"playerFaction", seat.faction.as_bytes());
    dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(human));
    // Both occupied slots of a skirmish game are marked, not only the
    // computer's (`reference/ea-GameLogic.cpp:1400-1440`).
    dict.set(keys.name_to_key(b"playerIsSkirmish"), DictValue::Bool(true));
    dict.set(
        keys.name_to_key(b"playerDisplayName"),
        DictValue::UnicodeString(format!("Player {index}").encode_utf16().collect()),
    );
    set_text(keys, &mut dict, b"playerAllies", b"");
    set_text(keys, &mut dict, b"playerEnemies", enemy);
    let color = data.multiplayer.colors.get(color).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the multiplayer settings have no color {color}"),
        )
    })?;
    dict.set(
        keys.name_to_key(b"playerColor"),
        DictValue::Int(color.color as i32),
    );
    dict.set(
        keys.name_to_key(b"playerNightColor"),
        DictValue::Int(color.color_night as i32),
    );
    dict.set(
        keys.name_to_key(b"multiplayerStartIndex"),
        DictValue::Int(index as i32),
    );
    dict.set(
        keys.name_to_key(b"multiplayerIsLocal"),
        DictValue::Bool(human),
    );
    // A computer slot's difficulty becomes the side's `skirmishDifficulty`,
    // which `Player::initFromDict` gives the AI; the default scenario
    // leaves it unset.
    if let Some(difficulty) = seat.difficulty {
        dict.set(
            keys.name_to_key(b"skirmishDifficulty"),
            DictValue::Int(difficulty),
        );
    }
    Ok(dict)
}

fn player_with_name(
    players: &PlayerList,
    keys: &mut NameKeyGenerator,
    name: &[u8],
) -> io::Result<usize> {
    let key = keys.name_to_key(name);
    players.find_player_with_name_key(key).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("no player named {}", String::from_utf8_lossy(name)),
        )
    })
}

/// One occupied game slot for `startNewGame`'s shroud pass: the player the
/// slot created and whether the slot's template is the observer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StartupShroudSlot {
    player: usize,
    observer_template: bool,
}

/// `GameLogic::startNewGame`'s initial shroud
/// (`reference/ea-GameLogic.cpp:1727-1756`): `ReplayObserver` is revealed
/// permanently, then every occupied slot is revealed permanently for an
/// observer template or, when `UseShroud` is off, once for an ordinary
/// player, which leaves the map fogged rather than shrouded.
///
/// A skirmish start sets `TheGameInfo` to `TheSkirmishGameInfo`
/// (`reference/ea-GameLogic.cpp:1198-1203`), so it takes the same `game`
/// slot loop as a replay; `isShroudInMultiplayer` is not conditional on a
/// network session.
fn reveal_start_new_game_shroud(
    partition: &mut PartitionManager,
    observer: usize,
    slots: &[StartupShroudSlot],
    shroud_in_multiplayer: bool,
) {
    partition.reveal_map_for_player_permanently(observer);
    for slot in slots {
        if slot.observer_template {
            partition.reveal_map_for_player_permanently(slot.player);
        } else if !shroud_in_multiplayer {
            partition.reveal_map_for_player(slot.player);
        }
    }
}

/// Assemble a two-slot America skirmish on a stock map and run its first
/// frames. `on_frame` is called with the live object list, the object
/// context and `ctx.frame` immediately before that frame's
/// `frame::update_objects`; its error ends the run and is returned
/// unchanged. An `update_objects` error is recorded in the summary instead.
pub fn run_scenario<F>(
    paths: &InstallPaths,
    options: &ScenarioOptions,
    mut on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut ObjectList, &mut NewObjectContext<'_>, u32) -> io::Result<()>,
{
    let seats = [Seat::default(), Seat::default()];
    run_game(
        paths,
        options,
        &seats,
        &GameSetup::default(),
        Some(options.frames),
        |frame| {
            let at = frame.ctx.frame;
            on_frame(frame.list, frame.ctx, at)?;
            Ok(true)
        },
    )
}

/// One skirmish slot's faction and, for a computer, its difficulty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    pub faction: String,
    /// `skirmishDifficulty` (`DIFFICULTY_EASY` 0 to `DIFFICULTY_HARD` 2);
    /// `None` leaves the side's difficulty unset.
    pub difficulty: Option<i32>,
}

impl Default for Seat {
    fn default() -> Self {
        Self {
            faction: "FactionAmerica".to_owned(),
            difficulty: None,
        }
    }
}

/// A live skirmish: the scenario's map and seed, the human's seat (slot 0)
/// and the computer's (slot 1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SkirmishOptions {
    pub scenario: ScenarioOptions,
    pub human: Seat,
    pub computer: Seat,
}

/// What a live game's callback sees before each frame: the state the last
/// frame left, the map, the human and computer players, and the command
/// list the frame will dispatch. Messages appended to `commands` run in
/// this frame's `processCommandList`, as a frame's network messages do
/// (`reference/ea-GameLogic.cpp:3688-3693`).
pub struct LiveFrame<'f, 'c> {
    pub list: &'f mut ObjectList,
    pub ctx: &'f mut NewObjectContext<'c>,
    pub height_map: &'f WorldHeightMap,
    pub commands: &'f mut CommandList,
    pub human: usize,
    pub computer: usize,
    /// The map's path and its file's bytes, as a save embeds them.
    pub map_name: &'f [u8],
    pub map_file: &'f [u8],
    /// The map's polygon triggers, which a save's `GameLogic` block lists.
    pub triggers: &'f [PolygonTrigger],
    /// The map's waypoints, which the team factory's snapshot names.
    pub waypoints: &'f [Waypoint],
    /// The game's secret unit content, which loading a save of a game that
    /// summoned it needs (`oxide_hour_logic::kaiju`).
    pub kaiju: Option<&'c oxide_hour_logic::kaiju::KaijuCell<'c>>,
}

/// [`run_scenario`]'s setup with each seat's faction and difficulty, then
/// frames until `on_frame` returns `false` or a frame stops. Each frame is
/// `GameLogic::update` dispatching the command list `on_frame` filled.
pub fn run_skirmish<F>(
    paths: &InstallPaths,
    options: &SkirmishOptions,
    on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    run_skirmish_with(paths, options, &GameSetup::default(), on_frame)
}

/// What a skirmish setup screen chooses beyond the seats: each slot's
/// `GameSlot::getColor` (`None` keeps slot 0's colour 0 and slot 1's 1) and
/// the game's starting cash (`GameInfo::getStartingCash`; `None` is
/// `DefaultStartingCash`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameSetup {
    pub colors: [Option<usize>; 2],
    pub starting_cash: Option<u32>,
}

/// [`run_skirmish`] with a setup screen's colours and starting cash.
pub fn run_skirmish_with<F>(
    paths: &InstallPaths,
    options: &SkirmishOptions,
    setup: &GameSetup,
    on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    run_game(
        paths,
        &options.scenario,
        &[options.human.clone(), options.computer.clone()],
        setup,
        None,
        on_frame,
    )
}

/// The scenario setup, then up to `frames` frames (unbounded for `None`),
/// each preceded by `on_frame`.
fn run_game<F>(
    paths: &InstallPaths,
    options: &ScenarioOptions,
    seats: &[Seat; 2],
    setup: &GameSetup,
    frames: Option<u32>,
    mut on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    let mut fs = paths.open_file_system()?;
    let mut data = load_game_data(&mut fs)?;

    let mut standard_scripts = Vec::new();
    if fs
        .copy(b"Data\\Scripts\\SkirmishScripts.scb", &mut standard_scripts)?
        .is_none()
    {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the installation has no Data\\Scripts\\SkirmishScripts.scb",
        ));
    }

    let (archive_name, bytes) = find_stock_map(paths, options.map.as_deref())?;
    let map_name = archive_name.replace("\\\\", "\\");

    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut map = LogicalMap::new(keys, templates);
    map.load(&bytes).map_err(|error| {
        io::Error::new(io::ErrorKind::InvalidData, format!("{map_name}: {error}"))
    })?;
    let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;

    // The occupied slots of a two-player skirmish: player0 is the human,
    // player1 the computer, both America (`reference/ea-GameLogic.cpp:
    // 1400-1480`). Their order is the slot order.
    let player0_slot = slot(
        &mut map.name_keys,
        &data,
        0,
        b"player0",
        true,
        b"player1",
        setup.colors[0].unwrap_or(0),
        &seats[0],
    )?;
    let player1_slot = slot(
        &mut map.name_keys,
        &data,
        1,
        b"player1",
        false,
        b"player0",
        setup.colors[1].unwrap_or(1),
        &seats[1],
    )?;
    let slots = [player0_slot, player1_slot];

    let mut force_skirmish_ai = data
        .ai_data_overrides
        .last()
        .unwrap_or(&data.ai_data)
        .force_skirmish_ai;
    {
        let mut ctx = NewGameContext {
            name_keys: &mut map.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: setup.starting_cash,
            force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: &logic.waypoints,
        };
        prepare_skirmish_game_sides(
            &mut map.sides,
            &slots,
            Some(&standard_scripts),
            &map.script_templates,
            &mut ctx,
        )?;
        force_skirmish_ai = ctx.force_skirmish_ai;
    }

    // Retail adds the observer after the occupied slots and before
    // `validateSides` (`reference/ea-GameLogic.cpp:1460-1490`).
    add_replay_observer(
        &mut map.sides,
        &mut map.name_keys,
        &mut data.player_templates,
        &data.multiplayer,
    )?;
    map.sides.validate_sides(&mut map.name_keys)?;

    let mut players = PlayerList::new(&mut map.name_keys);
    let mut teams = TeamFactory::default();
    {
        let mut ctx = NewGameContext {
            name_keys: &mut map.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: setup.starting_cash,
            force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: &logic.waypoints,
        };
        players.new_game(&mut teams, &mut map.sides, &mut ctx)?;
    }
    // `startNewGame` caches the players and sets the multiplayer victory
    // conditions (`reference/ea-GameLogic.cpp:1629-1630`).
    players.set_victory_conditions(VICTORY_NOBUILDINGS);

    // The client's height map, then the terrain logic's and terrain's
    // new-map setup.
    let height_map = WorldHeightMap::load(&bytes, 1)?;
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

    // `ScriptEngine::newMap`, from the sides the skirmish preparation left.
    let mut random = Random::new(options.seed);
    let scripts = oxide_hour_logic::script_engine::new_map_for_players(
        &teams,
        &mut map.name_keys,
        &mut random,
        &map.sides,
        &players,
    );

    let observer = player_with_name(&players, &mut map.name_keys, b"ReplayObserver")?;
    let player0 = player_with_name(&players, &mut map.name_keys, b"player0")?;
    // The occupied computer slot is start index 1; the map's own civilian
    // side is also a computer, so find the slot by its start index.
    let computer = (0..players.player_count)
        .find(|&player| players.players[player].mp_start_index == 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no computer slot"))?;

    let mut list = ObjectList::default();
    list.group_move_click_to_gather_factor = data.global_data.group_move_click_to_gather_factor;
    list.sell_percentage = data.global_data.sell_percentage;
    list.partition.init(&data.global_data, Some(&terrain));
    // `startNewGame`'s shroud, after the pathfinder's new map and before the
    // map objects load (`reference/ea-GameLogic.cpp:1727-1756`). A skirmish
    // start is a `GameInfo` game (`:1198-1203`), so it takes the same slot
    // loop as a replay. Both occupied skirmish slots are ordinary America
    // players, not the observer template, so with `UseShroud = No` each gets
    // the one-time reveal that leaves the map fogged.
    reveal_start_new_game_shroud(
        &mut list.partition,
        observer,
        &[
            StartupShroudSlot {
                player: player0,
                observer_template: false,
            },
            StartupShroudSlot {
                player: computer,
                observer_template: false,
            },
        ],
        data.multiplayer.shroud_in_multiplayer,
    );
    list.scripts = Some(scripts);
    oxide_hour_logic::script_engine::set_logical_audio(&mut list, &data.audio);
    crate::audio_length::set_audio_lengths(&mut list, paths, &data.audio);
    let options_for_placement = PlacementOptions {
        use_trees: data.global_data.use_trees,
        force_fluff_to_prop: false,
    };
    // The secret unit's stores, if a summon asks for them
    // (`oxide_hour_logic::kaiju`).
    let kaiju_cell = oxide_hour_logic::kaiju::KaijuCell::new(&data.damage_fxs);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut map.name_keys,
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

    let placed = place_map_objects(&mut map.objects, &mut list, &mut ctx, options_for_placement)?;
    crate::client_map::record(&placed);

    // `startNewGame` places every occupied slot's starting network building
    // and units after the map's objects and before the initial partition
    // update and `PlayerList::newMap` (`reference/ea-GameLogic.cpp:
    // 1935-2002`, `:2084`, `:2095`).
    let start_slots = [
        NetworkStartSlot::from_player(&ctx, 0, player0)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "player0 has no template"))?,
        NetworkStartSlot::from_player(&ctx, 1, computer).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "the computer has no template")
        })?,
    ];
    for &start_slot in &start_slots {
        place_network_buildings_for_player(&mut list, &mut ctx, &logic.waypoints, start_slot)?;
    }

    let mut stop = partition::update(&mut list, &mut ctx)
        .and_then(|()| ai_player::new_map(&mut list, &mut ctx))
        .err()
        .map(|error| (ctx.frame, error));

    if stop.is_none() {
        for _ in 0..options.start_frame {
            if let Err(error) = update_objects(&mut list, &mut ctx) {
                stop = Some((ctx.frame, error));
                break;
            }
        }
    }

    // An empty command list dispatches nothing, so a scenario that appends
    // no messages runs exactly `update_objects`' frames.
    let mut frames_run = 0;
    let mut commands = CommandList::default();
    if stop.is_none() {
        while frames.is_none_or(|limit| frames_run < limit) {
            let go = on_frame(&mut LiveFrame {
                list: &mut list,
                ctx: &mut ctx,
                height_map: &height_map,
                commands: &mut commands,
                human: player0,
                computer,
                map_name: map_name.as_bytes(),
                map_file: &bytes,
                triggers: &map.polygon_triggers.triggers,
                waypoints: &logic.waypoints,
                kaiju: Some(&kaiju_cell),
            })?;
            if !go {
                break;
            }
            frames_run += 1;
            oxide_hour_logic::kaiju::before_frame(
                &kaiju_cell,
                &mut list,
                &mut ctx,
                &commands,
                None,
            );
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: None,
                ai_overrides: &data.ai_data_overrides,
                ai_base: Some(&data.ai_data),
            };
            if let Err(error) = update_frame(&mut list, &mut ctx, Some(&mut hooks)) {
                stop = Some((ctx.frame, error));
                break;
            }
        }
    }

    Ok(ScenarioSummary {
        map_name,
        object_count: list.objects.len(),
        player_count: ctx.players.player_count,
        frames_run,
        stop,
    })
}

/// A skirmish as the shell's `TheSkirmishGameInfo` holds it: the map (its
/// `MapCache` path), the seed, the starting cash, the superweapon
/// restriction and the eight slots with their states, names, templates,
/// colours, start positions and teams (`-1` for random or none), and
/// `getLocalSlotNum`, the human at the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkirmishGame {
    pub game_info: oxide_hour_formats::game_info::GameInfo,
    pub local_slot: usize,
}

/// `reallyDoStart` and `GameLogic::startNewGame` for a `GAME_SKIRMISH` game
/// from its `GameInfo`, then frames as [`run_skirmish`] runs them, until
/// `on_frame` returns `false` or a frame stops.
///
/// The start is retail's (`reference/ea-GameLogic.cpp:1105-2370`): the
/// map's `map.ini`, the logic stream seeded with the game's seed, the
/// duplicate-colour cleanup, the random factions, colours and start
/// positions, one side per occupied slot with its allies and enemies by
/// team, the observer, the multiplayer scripts for two or more teams, and,
/// since `TheRecorder->isMultiplayer()` holds while `TheSkirmishGameInfo`
/// exists, trees, client-side fluff and each player's command center
/// selected. The callback's `human` is the local slot's player and its
/// `computer` the first computer slot's.
pub fn run_skirmish_game<F>(
    paths: &InstallPaths,
    game: &SkirmishGame,
    mut on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    start_game(
        paths,
        &game.game_info,
        game.local_slot,
        oxide_hour_logic::player::GameMode::Skirmish,
        |started| {
            let mut stop = started.stop.take();
            let mut frames_run = 0;
            let mut commands = CommandList::default();
            if stop.is_none() {
                loop {
                    let go = on_frame(&mut LiveFrame {
                        list: started.list,
                        ctx: started.ctx,
                        height_map: started.height_map,
                        commands: &mut commands,
                        human: started.human,
                        computer: started.computer,
                        map_name: started.map_name.as_bytes(),
                        map_file: started.map_file,
                        triggers: started.triggers,
                        waypoints: started.waypoints,
                        kaiju: Some(started.kaiju),
                    })?;
                    if !go {
                        break;
                    }
                    frames_run += 1;
                    oxide_hour_logic::kaiju::before_frame(
                        started.kaiju,
                        started.list,
                        started.ctx,
                        &commands,
                        None,
                    );
                    let mut hooks = FrameHooks {
                        commands: Some(&mut commands),
                        scheduled: None,
                        crc: None,
                        ai_overrides: started.ai_overrides,
                        ai_base: Some(started.ai_base),
                    };
                    if let Err(error) = update_frame(started.list, started.ctx, Some(&mut hooks)) {
                        stop = Some((started.ctx.frame, error));
                        break;
                    }
                }
            }
            Ok(ScenarioSummary {
                map_name: started.map_name.to_owned(),
                object_count: started.list.objects.len(),
                player_count: started.ctx.players.player_count,
                frames_run,
                stop,
            })
        },
    )
}

/// A game [`start_game`] has set up, for its driver: the live state, the
/// map, `map.ini`'s AI overrides for the logic CRC, the local slot's player
/// (`human`), the first computer slot's (`computer`, else `human`), and the
/// setup's first error (frame and error), if the start already stopped.
pub struct StartedGame<'f, 'c> {
    pub list: &'f mut ObjectList,
    pub ctx: &'f mut NewObjectContext<'c>,
    /// The game's secret unit content, which the driver hands
    /// `oxide_hour_logic::kaiju::before_frame` before every frame.
    pub kaiju: &'c oxide_hour_logic::kaiju::KaijuCell<'c>,
    pub height_map: &'f WorldHeightMap,
    pub ai_overrides: &'f [oxide_hour_data::ai_data::AiData],
    /// The loaded `AIData` the overrides were parsed over.
    pub ai_base: &'f oxide_hour_data::ai_data::AiData,
    pub human: usize,
    pub computer: usize,
    pub map_name: &'f str,
    /// The map file's bytes, as a save embeds them.
    pub map_file: &'f [u8],
    /// The map's polygon triggers.
    pub triggers: &'f [PolygonTrigger],
    /// The map's waypoints.
    pub waypoints: &'f [Waypoint],
    pub stop: Option<(u32, io::Error)>,
}

/// The lobby never offers more seats than the map has start positions
/// (`GameInfo`'s slot limit), so `populateRandomStartPosition` always finds
/// a free one for every player; past that, retail indexes its `taken` array
/// at -1. Refuse such a game (a hand-made `GameInfo` or a crafted replay)
/// before it starts.
pub(crate) fn check_seats(
    game_info: &oxide_hour_formats::game_info::GameInfo,
    num_players: i32,
    map_name: &str,
) -> io::Result<()> {
    use oxide_hour_formats::game_info::PLAYERTEMPLATE_OBSERVER;
    let seated = game_info
        .slots
        .iter()
        .filter(|slot| slot.is_occupied() && slot.player_template != PLAYERTEMPLATE_OBSERVER)
        .count();
    if seated > usize::try_from(num_players).unwrap_or(0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{map_name} has {num_players} start positions, too few for {seated} players"),
        ));
    }
    Ok(())
}

/// [`run_skirmish_game`]'s start for any multiplayer `mode` (`GAME_SKIRMISH`
/// or `GAME_LAN`): everything up to the first frame, then `drive` with the
/// started game.
pub fn start_game<R>(
    paths: &InstallPaths,
    game_info: &oxide_hour_formats::game_info::GameInfo,
    local_slot: usize,
    mode: oxide_hour_logic::player::GameMode,
    drive: impl FnOnce(&mut StartedGame<'_, '_>) -> io::Result<R>,
) -> io::Result<R> {
    use oxide_hour_formats::game_info::{MAX_SLOTS, PLAYERTEMPLATE_OBSERVER};
    use oxide_hour_logic::replay_start::{
        map_cache_start_spots, start_game_from_info, start_spot_layout, terrain_start_spots,
        ReplayStartInfo,
    };
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let mut game_info = game_info.clone();
    let mut fs = paths.open_file_system()?;
    let mut data = load_game_data(&mut fs)?;
    use crate::load_progress::{stage, update as progress};
    progress(stage::POST_PARTICLE_INI_LOAD);
    let mut map_cache_bytes = Vec::new();
    if fs
        .copy(b"Maps\\MapCache.ini", &mut map_cache_bytes)?
        .is_some()
    {
        data.load_ini(&map_cache_bytes, LoadType::Overwrite, None)
            .map_err(|error| invalid(format!("Maps\\MapCache.ini: {error:?}")))?;
    }
    let real_map = game_info.map.to_ascii_lowercase();
    let map_name = String::from_utf8_lossy(&real_map).into_owned();
    // A map of the user data's `Maps` (`TheMapCache->getUserMapDir()`):
    // its files and its cache entry come from there (`loadUserMaps`).
    let user_dir = oxide_hour_formats::vfs::USER_MAP_DIR;
    if real_map
        .get(..user_dir.len())
        .is_some_and(|m| m.eq_ignore_ascii_case(user_dir))
    {
        if let Some(root) = crate::lan_replay::user_data_dir() {
            oxide_hour_data::map_cache::scan_user_maps(&root, &mut data.map_cache)?;
            fs.set_user_data_root(root);
        }
    }
    // `GameLogic::loadMapINI` runs before the map is loaded.
    oxide_hour_logic::map_ini::load_map_ini(&mut fs, &mut data, &real_map)
        .map_err(|error| invalid(format!("{map_name}: {error}")))?;
    let mut stored_map = Vec::new();
    if fs.copy(&real_map, &mut stored_map)?.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("the skirmish map {map_name} is not in the installation"),
        ));
    }
    let bytes = read_chunk_file(stored_map)?;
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
    map.load(&bytes)
        .map_err(|error| invalid(format!("{map_name}: {error}")))?;
    let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;
    progress(stage::POST_LOAD_MAP);
    data.name_keys = std::mem::take(&mut map.name_keys);

    // `MapMetaData::m_numPlayers` and its start waypoints; a map outside
    // the cache falls back to eight (`reference/ea-GameLogic.cpp:815`).
    let (num_players, spots) = match data.map_cache.get(&real_map) {
        Some(meta) => (meta.num_players, map_cache_start_spots(&meta.waypoints)),
        None => (8, terrain_start_spots(&logic.waypoints)),
    };
    let layout = start_spot_layout(num_players, &spots);
    check_seats(&game_info, num_players, &map_name)?;

    let mut players = PlayerList::new(&mut data.name_keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(game_info.seed as u32);
    let scripts = {
        let info = ReplayStartInfo {
            game_info: &mut game_info,
            layout: &layout,
            local_slot: local_slot as i32,
            standard_scripts: standard_scripts.as_deref(),
            multiplayer_scripts: multiplayer_scripts.as_deref(),
            // `reallyDoStart`'s `MSG_NEW_GAME` passes `DIFFICULTY_NORMAL`.
            difficulty: oxide_hour_logic::player::DIFFICULTY_NORMAL,
            templates: &map.script_templates,
            waypoints: &logic.waypoints,
        };
        start_game_from_info(
            &mut players,
            &mut teams,
            &mut map.sides,
            &mut data,
            info,
            &mut random,
            mode,
        )?
    };
    crate::load_progress::resolved(&game_info);
    for (i, _) in game_info
        .slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.is_occupied())
    {
        progress(stage::SIDE_POPULATION + i as i32);
    }
    for done in [
        stage::POST_SIDE_LIST_INIT,
        stage::POST_PLAYER_LIST_RESET,
        stage::POST_SCRIPT_ENGINE_NEW_MAP,
        stage::POST_VICTORY_CONDITION_SETUP,
        stage::POST_VICTORY_CONDITION_SET_VICTORY_CONDITION,
        stage::POST_GHOST_OBJECT_MANAGER_RESET,
    ] {
        progress(done);
    }

    let height_map = WorldHeightMap::load(&bytes, 1)?;
    let mut weather = data.global_data.weather;
    if let Some(w) = map.world_info.as_ref().and_then(|w| w.weather) {
        weather = w as usize;
    }
    let mut time_of_day = data.global_data.time_of_day;
    if let Some(lighting) = &height_map.lighting {
        time_of_day = lighting.time_of_day as usize;
    }
    logic.new_map(&height_map);
    progress(stage::POST_TERRAIN_LOGIC_NEW_MAP);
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
    progress(stage::POST_BRIDGE_LOAD);
    terrain.terrain_types = Some(&data.terrain);
    terrain.waypoints = &logic.waypoints;

    let observer = player_with_name(&players, &mut data.name_keys, b"ReplayObserver")?;
    let slot_player = |players: &PlayerList, keys: &mut NameKeyGenerator, slot: usize| {
        let key = keys.name_to_key(format!("player{slot}").as_bytes());
        players.find_player_with_name_key(key)
    };
    let human = slot_player(&players, &mut data.name_keys, local_slot)
        .ok_or_else(|| invalid(format!("the local slot {local_slot} has no player")))?;
    let computer = (0..MAX_SLOTS)
        .filter(|&slot| game_info.slots[slot].is_ai())
        .find_map(|slot| slot_player(&players, &mut data.name_keys, slot))
        .unwrap_or(human);

    let mut list = ObjectList::default();
    list.group_move_click_to_gather_factor = data.global_data.group_move_click_to_gather_factor;
    list.sell_percentage = data.global_data.sell_percentage;
    // `startNewGame` copies the restriction from `TheGameInfo`
    // (`reference/ea-GameLogic.cpp:1213-1224`).
    list.superweapon_restriction = game_info.superweapon_restriction;
    list.max_beacons_per_player = data.multiplayer.max_beacons_per_player;
    list.partition.init(&data.global_data, Some(&terrain));
    progress(stage::POST_PATHFINDER_NEW_MAP);
    // `startNewGame`'s shroud (`reference/ea-GameLogic.cpp:1727-1756`).
    let mut shroud_slots = Vec::new();
    for slot in 0..MAX_SLOTS {
        if !game_info.slots[slot].is_occupied() {
            continue;
        }
        if let Some(player) = slot_player(&players, &mut data.name_keys, slot) {
            shroud_slots.push(StartupShroudSlot {
                player,
                observer_template: game_info.slots[slot].player_template == PLAYERTEMPLATE_OBSERVER,
            });
        }
    }
    reveal_start_new_game_shroud(
        &mut list.partition,
        observer,
        &shroud_slots,
        data.multiplayer.shroud_in_multiplayer,
    );
    list.scripts = Some(scripts);
    oxide_hour_logic::script_engine::set_logical_audio(&mut list, &data.audio);
    crate::audio_length::set_audio_lengths(&mut list, paths, &data.audio);

    // The secret unit's stores, if a summon asks for them
    // (`oxide_hour_logic::kaiju`).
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

    // `TheRecorder->isMultiplayer()` is true while `TheSkirmishGameInfo`
    // exists: trees on and fluff to props (`reference/ea-GameLogic.cpp:
    // 1770-1778`).
    let placement = PlacementOptions {
        use_trees: true,
        force_fluff_to_prop: true,
    };
    let placed = place_map_objects(&mut map.objects, &mut list, &mut ctx, placement)?;
    crate::client_map::record(&placed);

    // Each occupied slot's starting buildings and units, an observer's
    // aside (`reference/ea-GameLogic.cpp:1935-2010`).
    let mut progress_count = stage::LOOP_INITIAL_NETWORK_BUILDINGS;
    for slot in 0..MAX_SLOTS {
        let s = &game_info.slots[slot];
        if !s.is_occupied() || s.player_template == PLAYERTEMPLATE_OBSERVER {
            continue;
        }
        let Some(player) = slot_player(ctx.players, ctx.name_keys, slot) else {
            continue;
        };
        if let Some(start) = NetworkStartSlot::from_player(&ctx, slot, player) {
            place_network_buildings_for_player(&mut list, &mut ctx, &logic.waypoints, start)?;
        }
        progress(progress_count);
        progress_count += 1;
    }
    progress(stage::POST_INITIAL_NETWORK_BUILDINGS);

    let stop = partition::update(&mut list, &mut ctx)
        .and_then(|()| ai_player::new_map(&mut list, &mut ctx))
        .and_then(|()| {
            // The multiplayer start selects each active player's first
            // command center (`reference/ea-GameLogic.cpp:2289-2305`).
            oxide_hour_logic::dispatch::selection::select_command_centers_at_start(&mut list, &ctx)
        })
        .err()
        .map(|error| (ctx.frame, error));

    drive(&mut StartedGame {
        list: &mut list,
        ctx: &mut ctx,
        kaiju: &kaiju_cell,
        height_map: &height_map,
        ai_overrides: &data.ai_data_overrides,
        ai_base: &data.ai_data,
        human,
        computer,
        map_name: &map_name,
        map_file: &bytes,
        triggers: &map.polygon_triggers.triggers,
        waypoints: &logic.waypoints,
        stop,
    })
}

/// [`load_game_data`] with what the shell's single player screens read:
/// `CampaignManager::init`'s `Campaign.ini` when the startup list did not
/// load it, and `TheMapCache`.
pub fn load_campaign_data(fs: &mut FileSystem) -> io::Result<GameData> {
    let mut data = load_game_data(fs)?;
    let mut files: Vec<&[u8]> = vec![b"Maps\\MapCache.ini"];
    if data.campaigns.campaigns.is_empty() {
        files.push(b"Data\\INI\\Campaign.ini");
    }
    for name in files {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes)?.is_some() {
            data.load_ini(&bytes, LoadType::Overwrite, None)
                .map_err(|error| ini_error(name, error))?;
        }
    }
    Ok(data)
}

/// A single player game as `MSG_NEW_GAME` starts one: the campaign and
/// mission `TheCampaignManager` has, `setGameDifficulty`'s difficulty,
/// the rank points carried from the last mission and, for a challenge
/// campaign, the player's general (an index into `ChallengeGenerals`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignGame {
    pub campaign: Vec<u8>,
    pub mission: usize,
    /// 0 easy, 1 normal, 2 hard.
    pub difficulty: i32,
    pub rank_points: i32,
    pub general: Option<usize>,
}

/// `GameLogic::startNewGame` for a `GAME_SINGLE_PLAYER` game, then frames
/// as [`run_skirmish_game`] runs them. A campaign mission keeps its map's
/// sides (`start_campaign_game`); a challenge mission adds the general's
/// one game info slot as `player0` with a random colour and start, its
/// network buildings, and the challenge relationships after `newMap`
/// (`start_challenge_game`, `reference/ea-GameLogic.cpp:1200-1498`,
/// `:1935-2144`). The script engine runs at the game's difficulty
/// (`prepareNewGame`), and the human players get the carried rank points
/// (`m_rankPointsToAddAtGameStart`, `:2147-2162`). The callback's `human`
/// is the local player and its `computer` the first other computer
/// player.
pub fn run_campaign_game<F>(
    paths: &InstallPaths,
    game: &CampaignGame,
    on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    run_single_player(
        paths,
        SinglePlayerStart::Campaign(game),
        SinglePlayerOptions::default(),
        on_frame,
    )
}

/// A map started as the debug build's `-file` starts one
/// (`reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/Common/
/// GameEngine.cpp:693-714`): `MSG_NEW_GAME(GAME_SINGLE_PLAYER,
/// DIFFICULTY_NORMAL, 0)` after `InitRandom(0)`, with no current campaign,
/// so no challenge game info, no carried rank points and the map's own
/// sides (`start_campaign_game`). With `crc_every_frame`, the logic CRC is
/// taken where a solo `DEBUG_CRC` build takes it each frame inside its
/// `-DebugCRCFromFrame` window with `-ReplayCRCInterval 1`
/// (`GameLogic.cpp:3762-3789`), into [`misc::crc_history`]. This is the
/// port's side of `tools/mission_oracle.sh`.
pub fn run_map_file_game<F>(
    paths: &InstallPaths,
    map_path: &[u8],
    options: SinglePlayerOptions,
    on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    run_single_player(
        paths,
        SinglePlayerStart::MapFile(map_path),
        options,
        on_frame,
    )
}

/// The `MSG_ENABLE_RETALIATION_MODE` a `-file` start dispatches on frame 0.
///
/// `MSG_NEW_GAME` is dispatched by a `GameLogic::update` whose
/// `AI::update` still runs `PlayerList::update` on the pre-game list. Its
/// local player, player 0, is on a frame that is a multiple of
/// `LOGICFRAMES_PER_SECOND` (0), and `TheGlobalData->
/// m_clientRetaliationModeEnabled` (TRUE by default, `GlobalData.cpp:1084`,
/// with no `Retaliation` option) differs from its logical mode (FALSE,
/// `Player.cpp:533`). So it appends `MSG_ENABLE_RETALIATION_MODE(0, TRUE)`
/// (`Player.cpp:740-756`), which reaches the first in-game frame's command
/// list as player 0's message. Its dispatch creates and destroys player 0's
/// empty selection group (`GameLogicDispatch.cpp:364-381`), which uses up
/// an `AIGroup` id, and turns on the new player 0's logical retaliation.
/// The oracle shows it: player 0 posts it once before the map's players
/// exist and it is dispatched on frame 0, while the map's local player's
/// own posts never reach a solo `-file` game's command list.
fn pre_game_retaliation_message() -> oxide_hour_logic::command_list::GameMessage {
    let mut message = oxide_hour_logic::command_list::GameMessage::new(
        oxide_hour_logic::command_list::MSG_ENABLE_RETALIATION_MODE,
        0,
    );
    message
        .append_integer_argument(0)
        .append_boolean_argument(true);
    message
}

/// `TheInGameUI->getInputEnabled()`, as the script actions set it
/// (`doDisableInput`/`doEnableInput`, `reference/ea-ScriptActions.cpp:3200-3222`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InputEnabled(bool);

impl Default for InputEnabled {
    fn default() -> Self {
        Self(true)
    }
}

impl InputEnabled {
    /// Follow the frame's `DISABLE_INPUT` and `ENABLE_INPUT` in order.
    fn follow(&mut self, actions: &[oxide_hour_map::script::ScriptAction]) {
        use oxide_hour_map::script_templates::action;
        for a in actions {
            match a.action_type {
                action::DISABLE_INPUT => self.0 = false,
                action::ENABLE_INPUT => self.0 = true,
                _ => {}
            }
        }
    }
}

/// The local player's `MSG_ENABLE_RETALIATION_MODE` that reaches the next
/// frame's command list, if any.
///
/// `Player::update` of the local player (`Player.cpp:740-756`), on a frame
/// that is a multiple of `LOGICFRAMES_PER_SECOND`, posts
/// `MSG_ENABLE_RETALIATION_MODE(index, TRUE)` while its logical mode is off
/// (`m_clientRetaliationModeEnabled` is TRUE by default). The message
/// stream's `CommandTranslator` destroys every non-system message while
/// the in-game UI's input is disabled (`CommandXlat.cpp:2345-2350`,
/// `isSystemMessage` `:5163-5178`), so a post during a scripted
/// `DISABLE_INPUT` is lost and the next one after `ENABLE_INPUT` is
/// dispatched. A frame frozen by a script never reaches `Player::update`.
fn local_retaliation_post(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    input: &mut InputEnabled,
    frame: u32,
    played: bool,
) -> Option<oxide_hour_logic::command_list::GameMessage> {
    if let Some(actions) = list
        .scripts
        .as_mut()
        .and_then(|s| s.client_actions.as_mut())
    {
        input.follow(actions);
        actions.clear();
    }
    let local = ctx.players.local;
    let player = ctx.players.players.get(local)?;
    if !played
        || !frame.is_multiple_of(oxide_hour_data::fields::LOGICFRAMES_PER_SECOND)
        || player.retaliation_mode_enabled
        || !input.0
    {
        return None;
    }
    let mut message = oxide_hour_logic::command_list::GameMessage::new(
        oxide_hour_logic::command_list::MSG_ENABLE_RETALIATION_MODE,
        local as i32,
    );
    message
        .append_integer_argument(local as i32)
        .append_boolean_argument(true);
    Some(message)
}

/// What a single player game's start leaves to the machine or the caller.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SinglePlayerOptions {
    /// Take the logic CRC every this many frames ([`LogicCrc`]).
    pub crc_interval: Option<u32>,
    /// `startNewGame`'s `forceFluffToProp`: outside a multiplayer session
    /// it is the machine's static LOD below High (or Custom without
    /// volumetric shadows), which makes removable "fluff" map objects
    /// client-only props instead of logic objects
    /// (`reference/ea-GameLogic.cpp:1764-1778`, `:1862-1871`). The default,
    /// false, is the High static LOD a campaign game here has always used.
    pub force_fluff_to_prop: bool,
    /// A `-file` start's `MSG_NEW_GAME` difficulty (0 easy, 1 normal, 2
    /// hard). `GameEngine::init` sends `DIFFICULTY_NORMAL`, which None
    /// keeps; the shell's campaign start sends the chosen one
    /// (`MainMenu.cpp:330-342`), and `tools/mission_oracle.sh` patches the
    /// oracle to send it with `OXIDE_HOUR_MISSION_DIFFICULTY`.
    pub map_file_difficulty: Option<i32>,
    /// A `-file` start with ChallengeMenu's `setGeneralCampaign(general)`
    /// done first (`ChallengeMenu.cpp:180-197`, `:661-694`): the general's
    /// challenge campaign is current, at the mission whose map this is, and
    /// the challenge game info's one slot is the general's. The oracle gets
    /// the same from `tools/mission_oracle.sh`'s
    /// `OXIDE_HOUR_CHALLENGE_GENERAL`.
    pub map_file_general: Option<usize>,
}

/// How a `GAME_SINGLE_PLAYER` game was started.
enum SinglePlayerStart<'a> {
    /// The shell's campaign or challenge screens.
    Campaign(&'a CampaignGame),
    /// `-file <map>`: no current campaign, normal difficulty.
    MapFile(&'a [u8]),
}

fn run_single_player<F>(
    paths: &InstallPaths,
    start: SinglePlayerStart<'_>,
    options: SinglePlayerOptions,
    on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    let mut fs = paths.open_file_system()?;
    let mut data = load_campaign_data(&mut fs)?;
    let file_game;
    let (game, map_path, is_challenge) = match start {
        SinglePlayerStart::MapFile(map) => {
            let difficulty = options.map_file_difficulty.unwrap_or(1);
            match options.map_file_general {
                None => {
                    file_game = CampaignGame {
                        campaign: Vec::new(),
                        mission: 0,
                        difficulty,
                        rank_points: 0,
                        general: None,
                    };
                    (&file_game, map.to_ascii_lowercase(), false)
                }
                Some(general) => {
                    file_game = general_campaign_game(&mut data, general, map, difficulty)?;
                    let (map, challenge) = campaign_mission_map(&mut data, &file_game)?;
                    (&file_game, map, challenge)
                }
            }
        }
        SinglePlayerStart::Campaign(game) => {
            let (map, challenge) = campaign_mission_map(&mut data, game)?;
            (game, map, challenge)
        }
    };
    let file_start = matches!(start, SinglePlayerStart::MapFile(_));
    run_single_player_map(
        paths,
        fs,
        data,
        game,
        map_path,
        is_challenge,
        file_start,
        options,
        on_frame,
    )
}

/// `setGeneralCampaign(general)` (`ChallengeMenu.cpp:180-197`): the
/// general's campaign, at the mission that plays `map`.
fn general_campaign_game(
    data: &mut GameData,
    general: usize,
    map: &[u8],
    difficulty: i32,
) -> io::Result<CampaignGame> {
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let campaign = data
        .challenge_generals
        .position
        .get(general)
        .map(|persona| persona.campaign.clone())
        .filter(|campaign| !campaign.is_empty())
        .ok_or_else(|| invalid(format!("no challenge general {general}")))?;
    data.campaigns.set_campaign(&campaign);
    let mission = data
        .campaigns
        .current_campaign()
        .and_then(|c| {
            c.missions
                .iter()
                .position(|m| m.map_name.eq_ignore_ascii_case(map))
        })
        .ok_or_else(|| {
            invalid(format!(
                "the campaign {} has no mission on {}",
                String::from_utf8_lossy(&campaign),
                String::from_utf8_lossy(map)
            ))
        })?;
    Ok(CampaignGame {
        campaign,
        mission,
        difficulty,
        rank_points: 0,
        general: Some(general),
    })
}

/// `TheCampaignManager`'s campaign, mission and difficulty for `game`, and
/// the mission's map with whether the campaign is a challenge one.
fn campaign_mission_map(data: &mut GameData, game: &CampaignGame) -> io::Result<(Vec<u8>, bool)> {
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    data.campaigns.set_campaign(&game.campaign);
    let (map_path, is_challenge) = {
        let campaign = data.campaigns.current_campaign().ok_or_else(|| {
            invalid(format!(
                "no campaign {}",
                String::from_utf8_lossy(&game.campaign)
            ))
        })?;
        let mission = campaign.missions.get(game.mission).ok_or_else(|| {
            invalid(format!(
                "the campaign {} has no mission {}",
                String::from_utf8_lossy(&game.campaign),
                game.mission
            ))
        })?;
        (
            mission.map_name.to_ascii_lowercase(),
            campaign.is_challenge_campaign,
        )
    };
    data.campaigns.current_mission = Some(game.mission);
    data.campaigns.current_difficulty = match game.difficulty {
        0 => oxide_hour_data::campaign::GameDifficulty::Easy,
        2 => oxide_hour_data::campaign::GameDifficulty::Hard,
        _ => oxide_hour_data::campaign::GameDifficulty::Normal,
    };
    Ok((map_path, is_challenge))
}

#[allow(clippy::too_many_arguments)]
fn run_single_player_map<F>(
    paths: &InstallPaths,
    mut fs: FileSystem,
    mut data: GameData,
    game: &CampaignGame,
    map_path: Vec<u8>,
    is_challenge: bool,
    file_start: bool,
    options: SinglePlayerOptions,
    mut on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    use oxide_hour_logic::game_logic::{start_campaign_game, start_challenge_game};
    use oxide_hour_logic::network_start::place_challenge_network_buildings;
    use oxide_hour_logic::player::PlayerType;
    let _ = paths;
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let map_name = String::from_utf8_lossy(&map_path).into_owned();
    oxide_hour_logic::map_ini::load_map_ini(&mut fs, &mut data, &map_path)
        .map_err(|error| invalid(format!("{map_name}: {error}")))?;
    let mut stored_map = Vec::new();
    if fs.copy(&map_path, &mut stored_map)?.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("the mission map {map_name} is not in the installation"),
        ));
    }
    let bytes = read_chunk_file(stored_map)?;

    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut map = LogicalMap::new(keys, templates);
    map.load(&bytes)
        .map_err(|error| invalid(format!("{map_name}: {error}")))?;
    let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;

    // The challenge game info's one slot: the general's template and
    // display name, then `populateRandomSideAndColor`'s colour and
    // `populateRandomStartPosition`'s start (`reference/ea-GameLogic.cpp:
    // 781-820`, `ChallengeMenu.cpp:186-196`).
    let mut random = Random::new(0);
    let challenge_slot = if is_challenge {
        let persona = game
            .general
            .and_then(|g| data.challenge_generals.position.get(g))
            .filter(|p| !p.player_template_name.is_empty())
            .cloned()
            .ok_or_else(|| invalid("a challenge game needs its general".into()))?;
        let key = map.name_keys.name_to_key(&persona.player_template_name);
        let template = data
            .player_templates
            .find_index(key, &mut map.name_keys)
            .ok_or_else(|| {
                invalid(format!(
                    "no player template {}",
                    String::from_utf8_lossy(&persona.player_template_name)
                ))
            })?;
        let display = data.player_templates.templates[template]
            .display_name
            .clone()
            .unwrap_or_default();
        let colours = i32::try_from(data.multiplayer.colors.len()).unwrap_or(i32::MAX);
        if colours == 0 {
            return Err(invalid("the multiplayer settings have no colours".into()));
        }
        let colour = &data.multiplayer.colors[random.inclusive_i32(0, colours - 1) as usize];
        let seats = data.map_cache.get(&map_path).map_or(8, |m| m.num_players);
        let start = random.inclusive_i32(0, seats - 1);
        let keys = &mut map.name_keys;
        let mut dict = Dict::default();
        let mut text = |dict: &mut Dict, name: &[u8], value: &[u8]| {
            dict.set(
                keys.name_to_key(name),
                DictValue::AsciiString(value.to_vec()),
            );
        };
        text(&mut dict, b"playerName", b"player0");
        text(&mut dict, b"playerFaction", &persona.player_template_name);
        text(&mut dict, b"playerAllies", b"");
        text(&mut dict, b"playerEnemies", b"");
        dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(true));
        dict.set(
            keys.name_to_key(b"playerDisplayName"),
            DictValue::UnicodeString(display.iter().map(|&c| u16::from(c)).collect()),
        );
        dict.set(
            keys.name_to_key(b"playerColor"),
            DictValue::Int(colour.color as i32),
        );
        dict.set(
            keys.name_to_key(b"playerNightColor"),
            DictValue::Int(colour.color_night as i32),
        );
        dict.set(
            keys.name_to_key(b"multiplayerStartIndex"),
            DictValue::Int(start),
        );
        dict.set(
            keys.name_to_key(b"multiplayerIsLocal"),
            DictValue::Bool(true),
        );
        Some(dict)
    } else {
        None
    };

    let mut players = PlayerList::new(&mut map.name_keys);
    // `prepareNewGame`'s `setGlobalDifficulty`, before the players are made.
    players.global_difficulty = game.difficulty;
    let mut teams = TeamFactory::default();
    let mut scripts = {
        let mut ctx = NewGameContext {
            name_keys: &mut map.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: None,
            force_skirmish_ai: data
                .ai_data_overrides
                .last()
                .unwrap_or(&data.ai_data)
                .force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: &logic.waypoints,
        };
        match &challenge_slot {
            Some(slot) => start_challenge_game(
                &mut players,
                &mut teams,
                &mut map.sides,
                &mut ctx,
                &data.multiplayer,
                &mut random,
                slot,
            )?,
            None => start_campaign_game(
                &mut players,
                &mut teams,
                &mut map.sides,
                &mut ctx,
                &data.multiplayer,
                &mut random,
            )?,
        }
    };
    scripts.challenge = is_challenge;
    scripts.global_difficulty = game.difficulty;
    // The script actions the client sees, for `CommandTranslator`'s
    // input-disabled filter on the local player's retaliation posts.
    scripts.client_actions = Some(Vec::new());
    let local = players.local;
    let computer = (0..players.player_count)
        .find(|&p| p != local && players.players[p].player_type == PlayerType::Computer)
        .unwrap_or(local);

    let height_map = WorldHeightMap::load(&bytes, 1)?;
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

    // The partition manager is made for the map, and the script engine is
    // in before the map's objects (`reference/ea-GameLogic.cpp:1643-1644`,
    // `:2084`, `:2095`). Only `ReplayObserver` sees the whole map, plus a
    // challenge game info's slot when shroud is off in multiplayer
    // (`:1727-1756`): a campaign game has no game info, so its local
    // player starts shrouded.
    let challenge_generals = data.challenge_generals.clone();
    let mut list = ObjectList::default();
    list.group_move_click_to_gather_factor = data.global_data.group_move_click_to_gather_factor;
    list.sell_percentage = data.global_data.sell_percentage;
    list.partition.init(&data.global_data, Some(&terrain));
    {
        let observer = player_with_name(&players, &mut map.name_keys, b"ReplayObserver")?;
        let slots: Vec<StartupShroudSlot> = if challenge_slot.is_some() {
            vec![StartupShroudSlot {
                player: player_with_name(&players, &mut map.name_keys, b"player0")?,
                observer_template: false,
            }]
        } else {
            Vec::new()
        };
        reveal_start_new_game_shroud(
            &mut list.partition,
            observer,
            &slots,
            data.multiplayer.shroud_in_multiplayer,
        );
    }
    list.scripts = Some(scripts);
    oxide_hour_logic::script_engine::set_logical_audio(&mut list, &data.audio);
    crate::audio_length::set_audio_lengths(&mut list, paths, &data.audio);
    // The secret unit's stores, if a summon asks for them
    // (`oxide_hour_logic::kaiju`).
    let kaiju_cell = oxide_hour_logic::kaiju::KaijuCell::new(&data.damage_fxs);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut map.name_keys,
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
    let placement = PlacementOptions {
        use_trees: data.global_data.use_trees,
        force_fluff_to_prop: options.force_fluff_to_prop,
    };
    let placed = place_map_objects(&mut map.objects, &mut list, &mut ctx, placement)?;
    crate::client_map::record(&placed);
    // Only the game info's occupied slots get network buildings: a
    // challenge's `player0`, unless its general is locked.
    if challenge_slot.is_some() {
        let start = NetworkStartSlot::from_player(&ctx, 0, local)
            .ok_or_else(|| invalid("player0 has no template".into()))?;
        place_challenge_network_buildings(
            &mut list,
            &mut ctx,
            &logic.waypoints,
            &[start],
            &challenge_generals,
        )?;
    }

    let mut stop = partition::update(&mut list, &mut ctx)
        .and_then(|()| ai_player::new_map(&mut list, &mut ctx))
        .err()
        .map(|error| (ctx.frame, error));
    if challenge_slot.is_some() && stop.is_none() {
        let the_player = ctx.name_keys.name_to_key(b"ThePlayer");
        let civilian = ctx.name_keys.name_to_key(b"PlyrCivilian");
        let the_player = ctx.players.find_player_with_name_key(the_player);
        ctx.players
            .apply_challenge_relationships(ctx.teams, local, the_player, civilian);
    }
    for p in 0..ctx.players.player_count {
        if stop.is_some() || ctx.players.players[p].player_type != PlayerType::Human {
            continue;
        }
        let added = oxide_hour_logic::special_power::add_skill_points(
            &mut list,
            &mut ctx,
            p,
            game.rank_points,
        );
        if let Err(error) = added {
            stop = Some((ctx.frame, error));
        }
    }

    let mut frames_run = 0;
    let mut commands = CommandList::default();
    let mut input = InputEnabled::default();
    if file_start {
        commands.append(pre_game_retaliation_message());
    }
    let mut crc = options.crc_interval.map(LogicCrc::new);
    if stop.is_none() {
        loop {
            let go = on_frame(&mut LiveFrame {
                list: &mut list,
                ctx: &mut ctx,
                height_map: &height_map,
                commands: &mut commands,
                human: local,
                computer,
                map_name: map_name.as_bytes(),
                map_file: &bytes,
                triggers: &map.polygon_triggers.triggers,
                waypoints: &logic.waypoints,
                kaiju: Some(&kaiju_cell),
            })?;
            if !go {
                break;
            }
            frames_run += 1;
            oxide_hour_logic::kaiju::before_frame(
                &kaiju_cell,
                &mut list,
                &mut ctx,
                &commands,
                None,
            );
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: crc.as_mut(),
                ai_overrides: &data.ai_data_overrides,
                ai_base: Some(&data.ai_data),
            };
            let frame = ctx.frame;
            if let Err(error) = update_frame(&mut list, &mut ctx, Some(&mut hooks)) {
                stop = Some((ctx.frame, error));
                break;
            }
            if crc.is_some() {
                // The hook queues `MSG_LOGIC_CRC` for the next frame; a solo
                // game only compares it against a recording, which there is
                // none of, so it is dropped rather than collected.
                commands.reset();
            }
            let played = ctx.frame != frame;
            if let Some(message) =
                local_retaliation_post(&mut list, &ctx, &mut input, frame, played)
            {
                commands.append(message);
            }
        }
    }

    Ok(ScenarioSummary {
        map_name,
        object_count: list.objects.len(),
        player_count: ctx.players.player_count,
        frames_run,
        stop,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_data::global_data::GlobalData;

    /// The `-file` start's frame-0 message is the pre-game local player 0's
    /// `MSG_ENABLE_RETALIATION_MODE(0, TRUE)` (`Player.cpp:740-756`).
    #[test]
    fn a_file_start_queues_player_zeros_retaliation_message() {
        use oxide_hour_logic::command_list::{MessageArgument, MSG_ENABLE_RETALIATION_MODE};
        let msg = pre_game_retaliation_message();
        assert_eq!(msg.kind, MSG_ENABLE_RETALIATION_MODE);
        assert_eq!(msg.player, 0);
        assert!(matches!(
            msg.arguments[..],
            [MessageArgument::Integer(0), MessageArgument::Boolean(true)]
        ));
    }
    /// `CommandTranslator` drops the local player's retaliation post while
    /// a script has the input disabled (`CommandXlat.cpp:2345-2350`).
    #[test]
    fn scripted_input_follows_disable_and_enable_in_order() {
        use oxide_hour_map::script::ScriptAction;
        use oxide_hour_map::script_templates::action;
        let a = |action_type| ScriptAction {
            action_type,
            parameters: Vec::new(),
        };
        let mut input = InputEnabled::default();
        assert!(input.0);
        input.follow(&[a(action::DISABLE_INPUT)]);
        assert!(!input.0);
        input.follow(&[a(action::DISABLE_INPUT), a(action::ENABLE_INPUT)]);
        assert!(input.0);
    }
    use oxide_hour_logic::partition::CellShroudStatus;
    use oxide_hour_logic::player::MAX_PLAYER_COUNT;

    /// A crafted three-player game on a two-start map is refused before
    /// `populateRandomStartPosition` runs out of free spots; two players,
    /// or three with one of them an observer, still start.
    #[test]
    fn a_game_with_more_players_than_start_positions_is_refused() {
        let game = |slots: &str| {
            oxide_hour_formats::game_info::parse_ascii_string_to_game_info(
                format!("US=1;M=03maps/tournament desert;MC=15F63DEA;MS=144534;SD=1;C=100;SR=1;SC=50000;O=N;S={slots}X:X:X:X:X:;").as_bytes(),
            )
            .expect("the GameInfo parses")
        };
        let three = game("HBot,1A000001,8088,TT,0,3,-1,-1,1:CH,1,2,-1,-1:CH,2,4,-1,-1:");
        let error = check_seats(&three, 2, "maps\\tournament desert").unwrap_err();
        assert_eq!(
            error.to_string(),
            "maps\\tournament desert has 2 start positions, too few for 3 players"
        );
        assert!(check_seats(&three, 3, "m").is_ok());
        let with_observer = game("HBot,1A000001,8088,TT,0,-2,-1,-1,1:CH,1,2,-1,-1:CH,2,4,-1,-1:");
        assert!(check_seats(&with_observer, 2, "m").is_ok());
    }

    /// `GlobalData::default`'s zero cell size is clamped to one, and the unit
    /// extent's ceiling makes a 2x2 grid.
    fn manager() -> PartitionManager {
        let mut manager = PartitionManager::default();
        manager.init(&GlobalData::default(), None);
        manager
    }

    fn statuses(manager: &PartitionManager, player: usize) -> Vec<CellShroudStatus> {
        manager
            .cells
            .iter()
            .map(|cell| cell.shroud_status(player))
            .collect()
    }

    fn ordinary(player: usize) -> StartupShroudSlot {
        StartupShroudSlot {
            player,
            observer_template: false,
        }
    }

    #[test]
    fn skirmish_shroud_on_reveals_only_the_observer() {
        let mut manager = manager();
        reveal_start_new_game_shroud(&mut manager, 0, &[ordinary(1), ordinary(2)], true);
        assert_eq!(manager.cell_count, [2, 2]);
        assert!(statuses(&manager, 0)
            .iter()
            .all(|&status| status == CellShroudStatus::Clear));
        for player in 1..=3 {
            assert!(
                statuses(&manager, player)
                    .iter()
                    .all(|&status| status == CellShroudStatus::Shrouded),
                "player {player} was revealed with shroud on"
            );
        }
    }

    #[test]
    fn skirmish_shroud_off_fogs_every_occupied_ordinary_slot() {
        let mut manager = manager();
        reveal_start_new_game_shroud(&mut manager, 0, &[ordinary(1), ordinary(2)], false);
        assert!(statuses(&manager, 0)
            .iter()
            .all(|&status| status == CellShroudStatus::Clear));
        for player in 1..=2 {
            assert!(
                statuses(&manager, player)
                    .iter()
                    .all(|&status| status == CellShroudStatus::Fogged),
                "player {player} did not get the one-time reveal"
            );
        }
        // A player with no slot keeps the passive shroud.
        assert!(statuses(&manager, 3)
            .iter()
            .all(|&status| status == CellShroudStatus::Shrouded));
    }

    #[test]
    fn an_occupied_observer_slot_is_revealed_permanently_even_with_shroud_on() {
        let mut manager = manager();
        reveal_start_new_game_shroud(
            &mut manager,
            0,
            &[
                StartupShroudSlot {
                    player: 1,
                    observer_template: true,
                },
                ordinary(2),
            ],
            true,
        );
        assert!(statuses(&manager, 1)
            .iter()
            .all(|&status| status == CellShroudStatus::Clear));
        // A permanent reveal leaves the looker in place; undo fogged the map.
        manager.undo_reveal_map_for_player_permanently(1, MAX_PLAYER_COUNT);
        assert!(statuses(&manager, 1)
            .iter()
            .all(|&status| status == CellShroudStatus::Fogged));
        assert!(statuses(&manager, 2)
            .iter()
            .all(|&status| status == CellShroudStatus::Shrouded));
    }
}
