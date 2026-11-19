// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The shell `play` opens with, built from retail's layouts: the main
//! menu (`MainMenu.wnd`, its single player drop-down and its campaign
//! difficulty drop-down), the skirmish setup
//! (`SkirmishGameOptionsMenu.wnd`), the map list
//! (`SkirmishMapSelectMenu.wnd`) and the Generals' Challenge's general
//! select (`ChallengeMenu.wnd`).
//!
//! The setup keeps `TheSkirmishGameInfo`'s eight slots as the menu's
//! handlers change them (`handlePlayerSelection`, `handleColorSelection`,
//! `handlePlayerTemplateSelection`, `handleTeamSelection`,
//! `handleStartPositionSelection`), redraws the gadgets from them as
//! `UpdateSlotList` does, and starts the game from that `GameInfo`: the
//! logic resolves the random sides, colours and start positions. Retail
//! slides its menus in and out; this one swaps them at once. The options
//! and the exit's confirmation are `menus.rs`'s. The main menu's other
//! entries (replays, credits, custom missions) are greyed
//! (multiplayer is LAN only, `lan_shell`),
//! the player's name is the machine's and the battle honors stay at zero.
//!
//! A campaign (`ButtonUSA`, `ButtonGLA`, `ButtonChina`) sets
//! `TheCampaignManager`'s campaign and drops the difficulty select down;
//! its difficulty starts the campaign's first mission
//! (`prepareCampaignGame`, `setupGameStart`). The challenge's difficulty
//! opens the general select instead (`launchChallengeMenu`), whose play
//! starts the chosen general's campaign (`setGeneralCampaign`).
//!
//! The shell's sounds wait in [`Setup::sounds`] for the logic thread's
//! shell audio: a push button's `GUIClick` (`GadgetPushButton`'s
//! `GWM_LEFT_DOWN`), a combo box's (its `GWM_LEFT_UP`), and the general
//! select's announcer, `GUILogoMouseOver` over another general and the
//! chosen general's preview.

pub(crate) mod lan_shell;
mod skirmish_prefs;

use crate::campaign::Campaigns;
use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::hud::{HudFrame, HudTexture, ImageRef};
use crate::wnd::{Layout, MapPreview, SKINNY_BORDER};
use iron_dunes_data::game_text::GameText;
use iron_dunes_data::GameData;
use iron_dunes_formats::game_info::{
    GameInfo, GameSlot, SlotState, MAX_SLOTS, PLAYERTEMPLATE_MIN, PLAYERTEMPLATE_RANDOM,
};
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::{FileSystem, Source};
use iron_dunes_tools::headless::{CampaignGame, SkirmishGame};

/// The HUD texture id of the selected map's preview.
pub const PREVIEW_TEXTURE: u32 = 0xFFFE_0001;
/// The shell's first image texture id, clear of a game's.
const SHELL_TEXTURES: u32 = 0x4000_0000;

/// The slot states a computer slot's combo box offers, in its order (the
/// item data is the state): `GUI:Open`, `GUI:Closed`, then the computers.
const PLAYER_LABELS: [(&str, SlotState); 5] = [
    ("GUI:Open", SlotState::Open),
    ("GUI:Closed", SlotState::Closed),
    ("GUI:EasyAI", SlotState::EasyAi),
    ("GUI:MediumAI", SlotState::MedAi),
    ("GUI:HardAI", SlotState::BrutalAi),
];

/// `GREATER_NO_FPS_LIMIT`: a game speed above it is unlimited.
const GREATER_NO_FPS_LIMIT: i32 = 60;

/// A map the list offers.
#[derive(Debug, Clone, PartialEq)]
pub struct MapEntry {
    /// The `MapCache` path, which `--map` matches.
    pub file: String,
    pub label: String,
    pub players: i32,
    /// `m_extent`'s low and high x and y.
    pub extent: [f32; 4],
    /// `Player_<n>_Start` for each of the map's players, when it has one.
    pub starts: Vec<Option<[f32; 2]>>,
    /// `m_isOfficial`: a map of the game's own `Maps` directory, not the
    /// user data's.
    pub official: bool,
    /// `m_isMultiplayer`.
    pub multiplayer: bool,
    /// `m_supplyPositions` and `m_techPositions`: where the preview
    /// marks the supply sources and tech buildings.
    pub supply: Vec<[f32; 2]>,
    pub tech: Vec<[f32; 2]>,
}

/// What the player chose: the game and `reallyDoStart`'s frame limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub game: SkirmishGame,
    /// Frames a second: the game speed slider, 1000 for unlimited.
    pub fps: u32,
    /// A single player mission, which plays in place of the skirmish.
    pub campaign: Option<CampaignGame>,
    /// A LAN game: the lobby's start, for the game network.
    pub lan: Option<Box<iron_dunes_net::lan::api::LanGameStart>>,
}

/// What a click or key asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Start(Box<Choice>),
    /// The main menu's exit, which `QuitMessageBoxYesNo` confirms.
    Quit,
    /// The main menu's options (`TheShell->getOptionsLayout`).
    Options,
    /// `SaveLoad.wnd`'s load: `TheGameState->loadGame` of this save.
    Load(std::path::PathBuf),
    /// `ReplayMenu.wnd`'s load: `TheRecorder->playbackFile` of this replay.
    Replay(std::path::PathBuf),
    /// The replay list's delete (true) or copy question, for
    /// `MessageBox.wnd`; the answer comes back through
    /// [`Setup::answer_replay`].
    AskReplay {
        delete: bool,
    },
}

/// What the map list hides of the options screen beneath it, the slot
/// combo boxes besides.
const UNDER_MAP_SELECT: [&str; 8] = [
    "MapWindow",
    "StaticTextTeam",
    "StaticTextFaction",
    "StaticTextColor",
    "TextEntryMapDisplay",
    "ButtonSelectMap",
    "ButtonStart",
    "StaticTextMapPreview",
];

/// Which layout is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// The main menu, `single` with its single player drop-down.
    Main {
        single: bool,
    },
    /// The main menu's difficulty drop-down (`MapBorder4`) for the
    /// campaign chosen.
    Difficulty,
    Options,
    MapSelect,
    /// `ChallengeMenu.wnd`.
    Challenge,
    /// The multiplayer drop-down and the LAN screens (`lan_shell`).
    Lan(lan_shell::LanScreen),
    /// The main menu's load and replay drop-down (`MapBorder3`).
    LoadReplay,
    /// `SaveLoad.wnd`, its saved games to load.
    Load,
    /// `ReplayMenu.wnd`, the replays to play back.
    Replay,
    /// `CreditsMenu.wnd`'s scrolling credits.
    Credits,
}

/// The main menu's drop-downs, as its transitions know them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropDown {
    Main,
    Single,
    Multi,
    Difficulty,
    LoadReplay,
}

/// `TheTransitionHandler->load`: `WindowTransitions.ini`'s groups, and the
/// button flash's `Gradient`.
fn load_transitions(
    fs: &mut Option<FileSystem>,
    images: &mut Option<ImageLoader>,
) -> crate::transitions::Handler {
    let (Some(fs), Some(images)) = (fs.as_mut(), images.as_mut()) else {
        return crate::transitions::Handler::default();
    };
    transitions_from(fs, images)
}

/// `TheTransitionHandler->load` from `fs`.
pub(crate) fn transitions_from(
    fs: &mut FileSystem,
    images: &mut ImageLoader,
) -> crate::transitions::Handler {
    let mut data = GameData::default();
    let mut bytes = Vec::new();
    let name: &[u8] = b"Data\\INI\\WindowTransitions.ini";
    if steam_patch_copy(fs, name, &mut bytes) || matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
        let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
    }
    let mut handler = crate::transitions::Handler::new(&data.window_transitions);
    handler.gradient = images.find(fs, b"Gradient");
    handler
}

/// The Steam release's own copy of a client file, from one of its
/// `Patch*.big` archives. 1.04 loads every archive without overwrite in
/// `_stricmp` order, so `PatchWindow.big`'s `MainMenu.wnd` wins over
/// `WindowZH.big`'s, but `INIZH.big`'s `WindowTransitions.ini` wins over
/// `PatchINI.big`'s. The patch's transitions name the patch's new menu
/// buttons (`ButtonCustomMission`), so the two must come as a pair, as
/// the release's own executable reads them. The patch copy replaces only
/// a stock archive's from the same directory: a mod's file still wins, and
/// without a patch archive holding `name` nothing changes. Only the menus
/// read through this, never anything the simulation loads.
pub(crate) fn steam_patch_copy(fs: &mut FileSystem, name: &[u8], out: &mut Vec<u8>) -> bool {
    let Ok(Some(Source::Archive {
        archive: winner, ..
    })) = fs.resolve(name)
    else {
        return false;
    };
    let paths: Vec<std::path::PathBuf> = fs.archives().map(|p| p.to_path_buf()).collect();
    let is_patch = |path: &std::path::Path| {
        path.file_name()
            .and_then(|f| f.to_str())
            .is_some_and(|f| f.to_ascii_lowercase().starts_with("patch"))
    };
    let Some(winner_path) = paths.get(winner) else {
        return false;
    };
    if is_patch(winner_path) {
        return false;
    }
    let archives: Vec<usize> = (0..paths.len())
        .filter(|&i| is_patch(&paths[i]) && paths[i].parent() == winner_path.parent())
        .collect();
    for archive in archives {
        let entry = fs
            .archive_entries(archive)
            .iter()
            .position(|e| e.name.eq_ignore_ascii_case(name));
        if let Some(entry) = entry {
            out.clear();
            if fs.copy_archive_entry(archive, entry, out).is_ok() {
                return true;
            }
        }
    }
    out.clear();
    false
}

/// `NUM_GENERALS`.
const NUM_GENERALS: usize = iron_dunes_data::challenge::NUM_GENERALS;

/// `TELETYPE_SKIP`: the bio's characters an update types.
const TELETYPE_SKIP: usize = 2;

/// The shell's updates a second, for the bio's typing.
const SHELL_UPDATES_PER_SECOND: f32 = 30.0;

/// What `W3DDrawMapPreview` draws for `map`: its extent and supply and
/// tech positions (`positionAdditionalImages`), and the images it uses.
fn map_preview(
    fs: &mut FileSystem,
    images: &mut ImageLoader,
    map: Option<&MapEntry>,
) -> MapPreview {
    let mut find = |n: &str| images.find(fs, n.as_bytes());
    MapPreview {
        extent: map.map(|m| m.extent),
        supply: map.map(|m| m.supply.clone()).unwrap_or_default(),
        tech: map.map(|m| m.tech.clone()).unwrap_or_default(),
        cash: find("Cash"),
        tech_image: find("TecBuilding"),
        border: SKINNY_BORDER.map(&mut find),
    }
}

/// The difficulty drop-down's faction pictures, one shown for the side.
const DIFFICULTY_FACTIONS: [&str; 4] = [
    "WinFactionUSMedium",
    "WinFactionGLAMedium",
    "WinFactionChinaMedium",
    "WinFactionTrainingMedium",
];

/// A challenge general's button images (`MedallionRegular`,
/// `MedallionHilite`, `MedallionSelect` of its player template), its
/// small portrait, its bio's four lines and its `PreviewSound`.
#[derive(Debug, Clone, Default)]
struct GeneralButton {
    shown: bool,
    normal: Option<(ImageRef, [f32; 2])>,
    hilite: Option<ImageRef>,
    selected: Option<ImageRef>,
    portrait: Option<ImageRef>,
    bio: [String; 4],
    preview_sound: Vec<u8>,
}

/// A shell sound for the logic thread's audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellSound {
    /// `TheAudio->addAudioEvent` of a 2D event.
    Play(Vec<u8>),
    /// A general's preview: the last preview stops
    /// (`removeAudioEvent(lastPreviewSound)`) and this one plays.
    Preview(Vec<u8>),
}

/// The shell updates after the general select opens before its
/// announcer speaks. `ChallengeMenuUpdate` counts the updates that find
/// `TheTransitionHandler` finished (`introAudioMagicNumber`) and speaks on
/// the tenth. The main menu's shutdown waits for its transitions, so the
/// first update counts; the second (`initialGadgetDelay`) sets the
/// `ChallengeMenuFade` group, a `FULLFADE` whose ten frames the window
/// manager steps before each shell update, so it is finished again on
/// the twelfth and the tenth count comes on the twentieth. The push runs
/// within the main menu's update, and the stack's loop does not reach the
/// new screen until the next.
const INTRO_AUDIO_UPDATES: f32 = 20.0;

pub struct Setup {
    pub maps: Vec<MapEntry>,
    pub map: usize,
    /// `TheSkirmishGameInfo`'s slots; slot 0 is the local player.
    pub slots: [GameSlot; MAX_SLOTS],
    /// The faction box's entries after "Random": the template and its
    /// `SIDE:` name.
    sides: Vec<(i32, String)>,
    /// Each multiplayer colour's name and value.
    colour_names: Vec<(String, [u8; 4])>,
    /// The starting cash choices and the one chosen.
    cash: Vec<u32>,
    pub cash_choice: usize,
    /// `getSuperweaponRestriction`.
    pub superweapons_limited: bool,
    /// The game speed slider and `TheGlobalData->m_framesPerSecondLimit`.
    pub game_speed: i32,
    default_fps: i32,
    /// `--seed`, else each visit to the options rolls the clock's.
    fixed_seed: Option<u32>,
    seed: u32,
    pub screen: Screen,
    /// The map before the map list opened, for its cancel.
    map_before: usize,
    /// The map list shows the user data's maps (`RadioButtonUserMaps`),
    /// not the game's.
    user_maps: bool,
    /// Started: the screen says the map is loading.
    pub starting: bool,
    /// A message box's text, over the screen until clicked.
    pub message: Option<String>,
    fs: Option<FileSystem>,
    images: Option<ImageLoader>,
    text: Option<Text>,
    main: Option<Layout>,
    /// `TheTransitionHandler`, for the main menu's drop-downs.
    transitions: crate::transitions::Handler,
    /// The drop-down the transitions last showed.
    drop_down: Option<DropDown>,
    /// The main menu has been up: coming back to it runs `MainMenuInit`
    /// again (`Shell::doPop`'s `runInit`).
    main_shown: bool,
    /// `Skirmish.ini` is read and written ([`Self::with_skirmish_preferences`]):
    /// the player's own shell, not a test's.
    skirmish_prefs: bool,
    /// The single player drop-down's button under the mouse, by its
    /// emblem's side (`MainMenuFaction<side>`), and the one whose emblem
    /// waits for the transitions to finish (`showLogo`, `showSide`).
    logo_hover: Option<&'static str>,
    show_logo: Option<&'static str>,
    /// When the transitions last stepped and the part of a step owed.
    transition_clock: Option<(std::time::Instant, f32)>,
    /// Step the transitions once a draw (a scripted run's redraws), not
    /// by the clock.
    pub transitions_per_draw: bool,
    /// `FirstTimeRunningTheGame`'s fade in has run.
    faded_in: bool,
    options: Option<Layout>,
    map_select: Option<Layout>,
    user_name: String,
    /// The map whose preview the HUD has, and its picture's size.
    preview: Option<(usize, Option<(u32, u32)>)>,
    /// `Campaign.ini` and `ChallengeMode.ini`.
    pub campaigns: Campaigns,
    /// `TheCampaignManager->setCampaign`'s campaign; empty for the
    /// challenge, whose difficulty opens the general select
    /// (`launchChallengeMenu`).
    campaign: Vec<u8>,
    /// The difficulty drop-down's faction picture.
    faction_window: &'static str,
    challenge: Option<Layout>,
    /// `TheChallengeGenerals->getCurrentDifficulty`.
    challenge_difficulty: i32,
    generals: Vec<GeneralButton>,
    /// `lastButtonIndex`: the general chosen.
    pub general: Option<usize>,
    /// The general under the mouse (`lastHilitedIndex`).
    hovered: Option<usize>,
    /// The general whose bio is typing and when it began.
    bio: Option<(usize, std::time::Instant)>,
    /// When the general select opened, until its announcer has spoken
    /// (`hasPlayedIntroAudio`).
    intro_audio: Option<std::time::Instant>,
    /// The sounds asked for since the window last took them.
    pub sounds: Vec<ShellSound>,
    /// A single player game's load screen, while its map loads, and the
    /// movie it would have played.
    load_screen: Option<(Layout, String)>,
    /// The load screen's progress bar for the local player
    /// (`LoadScreen::update`), and for `MultiPlayerLoadScreen` the local
    /// slot whose resolved game rebuilds it.
    load_bar: Option<String>,
    load_local: Option<usize>,
    /// The skirmish started from the options screen and its local slot,
    /// as its start resolved it, for its record
    /// ([`Self::record_skirmish`]).
    stats_game: Option<(GameInfo, usize)>,
    /// `MultiplayerSettings`' `ShowRandomPlayerTemplate` and
    /// `ShowRandomColor`: another player's random side and colour stay
    /// hidden on the load screen.
    show_random: (bool, bool),
    /// While the first skirmish load's title shows: when its progress bar
    /// comes up.
    title_until: Option<std::time::Instant>,
    /// Each player template's name, display name and general features
    /// label, for `MultiPlayerLoadScreen::init`.
    templates: Vec<LoadTemplate>,
    /// The LAN lobby and its screens.
    lan: lan_shell::LanShell,
    /// `SaveLoad.wnd`, and the load list made of it while up.
    save_load: Option<Layout>,
    /// `CreditsMenu.wnd`: the picture behind the credits.
    credits_layout: Option<Layout>,
    save_menu: Option<crate::save_menu::SaveLoadMenu>,
    /// `ReplayMenu.wnd`, and the replay list made of it while up.
    replay_layout: Option<Layout>,
    replay_menu: Option<crate::replay_menu::ReplayMenu>,
    /// `Credits.ini` and `Language.ini`'s fonts, and the roll while up.
    credits_data: Option<(
        iron_dunes_data::credits::Credits,
        iron_dunes_data::language::GlobalLanguage,
    )>,
    credits: Option<crate::credits::CreditsRoll>,
    /// `buttonCredits` pushed `CreditsMenu.wnd`: the main menu's
    /// shutdown waits for its `MainMenuDefaultMenu` reverse to finish
    /// (`MainMenuUpdate`'s `shutdownComplete`) before `CreditsMenuInit`.
    credits_pending: bool,
}

/// `MainMenuInit`'s hidden windows: the drop-downs but the main one,
/// `initialHide`'s faction pictures, `showSelectiveButtons(SHOW_NONE)`'s
/// save buttons, and the update and map pack links with nothing to get.
const MAIN_HIDDEN: [&str; 32] = [
    "MapBorder",
    "MapBorder1",
    "MapBorder3",
    "MapBorder4",
    "WinFactionGLA",
    "WinFactionChina",
    "WinFactionUS",
    "WinGrowMarker",
    "WinFactionTraining",
    "WinFactionTrainingSmall",
    "WinFactionTrainingMedium",
    "WinFactionSkirmish",
    "WinFactionSkirmishSmall",
    "WinFactionSkirmishMedium",
    "WinFactionUSSmall",
    "WinFactionUSMedium",
    "WinFactionGLASmall",
    "WinFactionGLAMedium",
    "WinFactionChinaSmall",
    "WinFactionChinaMedium",
    "ButtonUSARecentSave",
    "ButtonUSALoadGame",
    "ButtonGLARecentSave",
    "ButtonGLALoadGame",
    "ButtonChinaRecentSave",
    "ButtonChinaLoadGame",
    "ButtonGetUpdate",
    "ButtonGetMapPack",
    "GreenDot",
    "Clock",
    "ShellMenuScheme",
    "StaticTextSelectDifficulty",
];

/// A player template as the multiplayer load screen shows it.
#[derive(Debug, Clone, Default)]
struct LoadTemplate {
    name: Vec<u8>,
    display: String,
    features: Vec<u8>,
    /// `getSide`, which `SkirmishStats.ini`'s `LastHouse` keeps.
    side: String,
}

/// `ShellGameLoadScreen::init`'s hold on the title screen, `3000` ms.
const TITLE_SECONDS: u64 = 3;

/// The main menu's entries this port does not have.
const MAIN_UNAVAILABLE: [&str; 1] = ["ButtonCustomMission"];

/// `PopulatePlayerTemplateComboBox`'s factions: every template with a
/// starting building whose general is not locked, one per side, named
/// `SIDE:<side>`.
fn playable_sides(data: &GameData) -> Vec<(i32, Vec<u8>)> {
    let mut seen = std::collections::HashSet::new();
    let mut sides = Vec::new();
    for (index, template) in data.player_templates.templates.iter().enumerate() {
        if template.starting_building.is_empty() {
            continue;
        }
        let locked = data
            .name_keys
            .key_to_name(template.name_key)
            .and_then(|name| data.challenge_generals.by_template_name(name))
            .is_some_and(|general| !general.starts_enabled);
        if locked {
            continue;
        }
        let mut side = b"SIDE:".to_vec();
        side.extend_from_slice(&template.side);
        if seen.insert(side.clone()) {
            sides.push((index as i32, side));
        }
    }
    sides
}

/// The template a faction name has, if it is offered.
fn template_named(data: &GameData, name: &str) -> i32 {
    data.player_templates
        .templates
        .iter()
        .position(|t| data.name_keys.key_to_name(t.name_key) == Some(name.as_bytes()))
        .map_or(PLAYERTEMPLATE_RANDOM, |i| i as i32)
}

/// `GetTickCount`'s stand-in: milliseconds of the clock.
fn tick_count() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u32)
}

impl Setup {
    /// A scripted run: the transitions step once a draw.
    pub fn with_transitions_per_draw(mut self, per_draw: bool) -> Self {
        self.transitions_per_draw = per_draw;
        self
    }

    /// The defaults with slot 1's computer copied into the next
    /// `count - 1` slots, for a scripted game of more players.
    pub fn with_opponents(mut self, count: usize) -> Self {
        for i in 2..=count.min(MAX_SLOTS - 1) {
            self.slots[i] = self.slots[1].clone();
        }
        self
    }

    /// `SkirmishGameOptionsMenuInit` without a `Skirmish.ini`, for a shell
    /// started without setup flags: the local player and the computer in
    /// slot 1 on Random (`getPreferredFaction`; slot 1 is slot 0's copy),
    /// that computer Easy (`SkirmishBattleHonors` has no wins), the other
    /// slots Open as retail 1.04 shows them, and `getDefaultMap`: the
    /// map cache's first multiplayer map by path.
    pub fn with_retail_defaults(mut self) -> Self {
        let easy = self.fetch("GUI:EasyAI");
        let open = self.fetch("GUI:Open");
        self.slots[0].player_template = PLAYERTEMPLATE_RANDOM;
        self.slots[1].state = SlotState::EasyAi;
        self.slots[1].name = easy.encode_utf16().collect();
        self.slots[1].player_template = PLAYERTEMPLATE_RANDOM;
        for slot in &mut self.slots[2..] {
            slot.state = SlotState::Open;
            slot.name = open.encode_utf16().collect();
        }
        if let Some(first) =
            (0..self.maps.len()).min_by_key(|&k| self.maps[k].file.to_ascii_lowercase())
        {
            self.map = first;
            self.map_before = first;
        }
        self
    }

    /// The multiplayer maps of two or more players from `MapCache.ini`,
    /// named as the game names them, the layouts and the defaults: the
    /// local player in slot 0 with `faction`, a computer of `difficulty`
    /// with `ai_faction` in slot 1 and the other slots closed
    /// (`SkirmishGameOptionsMenuInit`).
    pub fn new(
        mut fs: Option<FileSystem>,
        text: Option<&GameText>,
        map: Option<&str>,
        faction: &str,
        ai_faction: &str,
        difficulty: i32,
        seed: u32,
    ) -> Self {
        let mut maps = Vec::new();
        let mut data = GameData::default();
        if let Some(fs) = &mut fs {
            if let Ok(loaded) = iron_dunes_tools::headless::load_game_data(fs) {
                data = loaded;
            }
            let mut bytes = Vec::new();
            if matches!(fs.copy(b"Maps\\MapCache.ini", &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
            // `CreditsManager::load` and `GlobalLanguage::init`.
            let language = iron_dunes_data::language::language_file_name("English");
            for name in [&b"Data\\INI\\Credits.ini"[..], &language] {
                let mut bytes = Vec::new();
                if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                    let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
                }
            }
            // `MapCache::updateCache`: the user data's maps join the
            // game's (`loadUserMaps`); the shell reads them from there.
            if let Some(root) = iron_dunes_tools::lan_replay::user_data_dir() {
                // `MapFileHandling` marks the objects whose templates are
                // tech buildings or preview supply sources.
                let kinds = iron_dunes_data::map_cache::preview_kinds(&data.things);
                let _ = iron_dunes_data::map_cache::scan_user_maps_with(
                    &root,
                    &mut data.map_cache,
                    &kinds,
                );
                fs.set_user_data_root(root);
            }
            for (key, meta) in &data.map_cache {
                // The game's own maps list only as multiplayer maps; a user
                // map's list shows its other maps too (`populateMapListbox`
                // with `isMultiplayer` FALSE, then TRUE).
                let dir = iron_dunes_formats::vfs::USER_MAP_DIR;
                let user = key
                    .get(..dir.len())
                    .is_some_and(|k| k.eq_ignore_ascii_case(dir));
                if !user && (!meta.is_multiplayer || meta.num_players < 2) {
                    continue;
                }
                let label = match text {
                    Some(t) => String::from_utf16_lossy(&meta.display_text(t)),
                    None => String::new(),
                };
                let file = String::from_utf8_lossy(key).into_owned();
                let label = if label.trim().is_empty() {
                    folder_name(&file)
                } else {
                    label
                };
                let starts = (0..meta.num_players)
                    .map(|i| {
                        let name = format!("Player_{}_Start", i + 1);
                        meta.waypoints.get(name.as_bytes()).map(|p| [p.x, p.y])
                    })
                    .collect();
                let (lo, hi) = meta.extent;
                maps.push(MapEntry {
                    file,
                    label,
                    players: meta.num_players,
                    extent: [lo.x, lo.y, hi.x, hi.y],
                    starts,
                    official: !user,
                    multiplayer: meta.is_multiplayer,
                    supply: meta.supply_positions.iter().map(|p| [p.x, p.y]).collect(),
                    tech: meta.tech_positions.iter().map(|p| [p.x, p.y]).collect(),
                });
            }
        }
        maps.sort_by(|a, b| {
            a.label
                .to_ascii_lowercase()
                .cmp(&b.label.to_ascii_lowercase())
        });
        let wanted = map.unwrap_or("Tournament Desert").to_ascii_lowercase();
        let selected = maps
            .iter()
            .position(|m| m.file.to_ascii_lowercase().contains(&wanted))
            .unwrap_or(0);
        let fetch = |label: &[u8], fallback: &str| match text {
            Some(t) => {
                let (s, found) = t.fetch(label);
                if found {
                    String::from_utf16_lossy(&s)
                } else {
                    fallback.to_owned()
                }
            }
            None => fallback.to_owned(),
        };
        let templates: Vec<LoadTemplate> = data
            .player_templates
            .templates
            .iter()
            .map(|t| {
                let name = data
                    .name_keys
                    .key_to_name(t.name_key)
                    .map(<[u8]>::to_vec)
                    .unwrap_or_default();
                let display = t
                    .display_name
                    .as_deref()
                    .map_or_else(String::new, |l| fetch(l, &String::from_utf8_lossy(l)));
                LoadTemplate {
                    name,
                    display,
                    features: t.general_features.clone(),
                    side: String::from_utf8_lossy(&t.side).into_owned(),
                }
            })
            .collect();
        let sides = playable_sides(&data)
            .into_iter()
            .map(|(index, label)| {
                let fallback = String::from_utf8_lossy(&label[5..]).into_owned();
                (index, fetch(&label, &fallback))
            })
            .collect();
        let mp = &data.multiplayer;
        let show_random = (mp.show_random_player_template, mp.show_random_color);
        let colour_names = mp
            .colors
            .iter()
            .map(|c| {
                let name = String::from_utf8_lossy(&c.tooltip_name).into_owned();
                let argb = c.color;
                (
                    fetch(name.as_bytes(), &name),
                    [(argb >> 16) as u8, (argb >> 8) as u8, argb as u8, 255],
                )
            })
            .collect();
        let cash = if mp.starting_money.is_empty() {
            vec![10000]
        } else {
            mp.starting_money.clone()
        };
        let cash_choice = mp
            .default_starting_money
            .and_then(|d| cash.iter().position(|&c| c == d))
            .unwrap_or(0);
        let default_fps = match data.global_data.frames_per_second_limit {
            0 => 30,
            n => n,
        };
        let user_name = crate::play::machine_name().unwrap_or_else(|| "Player".to_owned());
        let mut slots: [GameSlot; MAX_SLOTS] = std::array::from_fn(|_| GameSlot::default());
        slots[0] = GameSlot {
            state: SlotState::Player,
            name: user_name.encode_utf16().collect(),
            player_template: template_named(&data, faction),
            ..GameSlot::default()
        };
        let ai = match difficulty {
            0 => 2,
            1 => 3,
            _ => 4,
        };
        let (label, state) = PLAYER_LABELS[ai];
        slots[1] = GameSlot {
            state,
            name: fetch(label.as_bytes(), label).encode_utf16().collect(),
            player_template: template_named(&data, ai_faction),
            is_accepted: true,
            ..GameSlot::default()
        };
        for slot in &mut slots[2..] {
            slot.name = fetch(b"GUI:Closed", "Closed").encode_utf16().collect();
        }
        let (mut images, gui_text, main, options, map_select, challenge, campaigns, generals) =
            match &mut fs {
                Some(fs) => {
                    let mut images = ImageLoader::new(fs).numbered_from(SHELL_TEXTURES);
                    let gui_text = Text::load(fs);
                    let mut load = |name: &[u8]| Layout::load(fs, &mut images, &gui_text, name);
                    let main = load(b"Window\\Menus\\MainMenu.wnd");
                    let options = load(b"Window\\Menus\\SkirmishGameOptionsMenu.wnd");
                    let map_select = load(b"Window\\Menus\\SkirmishMapSelectMenu.wnd");
                    let challenge = load(b"Window\\Menus\\ChallengeMenu.wnd");
                    let campaigns = Campaigns::load(fs);
                    let generals =
                        general_buttons(fs, &mut images, &data, &campaigns, |l| fetch(l, ""));
                    (
                        Some(images),
                        Some(gui_text),
                        main,
                        options,
                        map_select,
                        challenge,
                        campaigns,
                        generals,
                    )
                }
                None => (
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Campaigns::default(),
                    Vec::new(),
                ),
            };
        let transitions = load_transitions(&mut fs, &mut images);
        let (save_load, credits_layout, replay_layout) = match (&mut fs, &mut images, &gui_text) {
            (Some(fs), Some(images), Some(t)) => (
                Layout::load(fs, images, t, b"Window\\Menus\\SaveLoad.wnd"),
                Layout::load(fs, images, t, b"Window\\Menus\\CreditsMenu.wnd"),
                Layout::load(fs, images, t, b"Window\\Menus\\ReplayMenu.wnd"),
            ),
            _ => (None, None, None),
        };
        let credits_data =
            (!data.credits.lines.is_empty()).then(|| (data.credits.clone(), data.language.clone()));
        let fixed_seed = (seed != 0).then_some(seed);
        let mut setup = Self {
            maps,
            map: selected,
            slots,
            sides,
            colour_names,
            cash,
            cash_choice,
            superweapons_limited: false,
            game_speed: default_fps.clamp(15, 61),
            default_fps,
            fixed_seed,
            seed: fixed_seed.unwrap_or_else(tick_count),
            screen: Screen::Main { single: false },
            map_before: selected,
            user_maps: false,
            starting: false,
            message: None,
            fs,
            images,
            text: gui_text,
            main,
            transitions,
            drop_down: None,
            main_shown: false,
            skirmish_prefs: false,
            logo_hover: None,
            show_logo: None,
            transition_clock: None,
            transitions_per_draw: false,
            faded_in: false,
            options,
            map_select,
            user_name,
            preview: None,
            campaigns,
            campaign: Vec::new(),
            faction_window: DIFFICULTY_FACTIONS[0],
            challenge,
            challenge_difficulty: 1,
            generals,
            general: None,
            hovered: None,
            bio: None,
            intro_audio: None,
            sounds: Vec::new(),
            load_screen: None,
            load_bar: None,
            load_local: None,
            stats_game: None,
            show_random,
            title_until: None,
            templates,
            lan: lan_shell::LanShell::default(),
            save_load,
            credits_layout,
            save_menu: None,
            replay_layout,
            replay_menu: None,
            credits_data,
            credits: None,
            credits_pending: false,
        };
        setup.init_main();
        setup.init_options();
        setup
    }

    fn fetch(&self, label: &str) -> String {
        self.text
            .as_ref()
            .map_or_else(|| label.to_owned(), |t| t.fetch_shown(label.as_bytes()))
    }

    /// The label's text, or `fallback` when the table lacks it.
    fn fetch_or(&self, label: &str, fallback: &str) -> String {
        self.text
            .as_ref()
            .and_then(|t| t.fetch_raw(label.as_bytes()))
            .unwrap_or_else(|| fallback.to_owned())
    }

    /// `MainMenuInit`'s hiding and the greyed entries.
    fn init_main(&mut self) {
        let Some(main) = &mut self.main else { return };
        for name in MAIN_HIDDEN {
            main.hide(name, true);
        }
        for name in MAIN_UNAVAILABLE {
            if let Some(s) = main.state_of(name) {
                s.disabled = true;
            }
        }
    }

    /// `InitSkirmishGameGadgets`: the slot combo boxes' fixed entries, the
    /// starting cash and the honors.
    fn init_options(&mut self) {
        let white = [255, 255, 255, 255];
        let players: Vec<(String, [u8; 4])> = PLAYER_LABELS
            .iter()
            .map(|(l, _)| (self.fetch(l), white))
            .collect();
        let mut sides = vec![(self.fetch_or("GUI:Random", "Random"), white)];
        sides.extend(self.sides.iter().map(|(_, s)| (s.clone(), white)));
        let mut side_data = vec![PLAYERTEMPLATE_RANDOM];
        side_data.extend(self.sides.iter().map(|(i, _)| *i));
        // `PopulateTeamComboBox`: `Team:0` (none) then four teams.
        let teams: Vec<(String, [u8; 4])> = (0..=MAX_SLOTS / 2)
            .map(|t| (self.fetch_or(&format!("Team:{t}"), &t.to_string()), white))
            .collect();
        let format = self.fetch("GUI:StartingMoneyFormat");
        let cash: Vec<(String, [u8; 4])> = self
            .cash
            .iter()
            .map(|&c| (money(&format, c), white))
            .collect();
        let cash_data: Vec<i32> = self.cash.iter().map(|&c| c as i32).collect();
        let name = self.user_name.clone();
        let speed = self.game_speed;
        // `populateSkirmishBattleHonors`, from `SkirmishStats.ini`.
        let stats = crate::skirmish_stats::Stats::load();
        let official: Vec<(String, i32)> = self
            .maps
            .iter()
            .filter(|m| m.official && m.multiplayer)
            .map(|m| (m.file.clone(), m.players))
            .collect();
        let cells = stats.honor_cells(&official);
        let honors = match (&mut self.fs, &mut self.images) {
            (Some(fs), Some(images)) => battle_honor_rows(cells, |n| images.find(fs, n.as_bytes())),
            _ => Vec::new(),
        };
        let values = [
            ("LossesValue", stats.losses()),
            ("WinsValue", stats.wins()),
            ("StreakValue", stats.win_streak()),
            ("BestStreakValue", stats.best_win_streak()),
        ];
        let Some(o) = &mut self.options else { return };
        for slot in 0..MAX_SLOTS {
            if let Some(s) = o.state_of(&format!("ComboBoxPlayer{slot}")) {
                s.items = players.clone();
                s.item_data = PLAYER_LABELS.iter().map(|(_, st)| *st as i32).collect();
            }
            if let Some(s) = o.state_of(&format!("ComboBoxPlayerTemplate{slot}")) {
                s.items = sides.clone();
                s.item_data = side_data.clone();
            }
            if let Some(s) = o.state_of(&format!("ComboBoxTeam{slot}")) {
                s.items = teams.clone();
                s.item_data = (-1..(MAX_SLOTS / 2) as i32).collect();
            }
        }
        if let Some(s) = o.state_of("ComboBoxStartingCash") {
            s.items = cash;
            s.item_data = cash_data;
        }
        if let Some(s) = o.state_of("ListboxInfo") {
            s.image_rows = honors;
        }
        if let Some(s) = o.state_of("TextEntryPlayerName") {
            s.text = Some(name);
        }
        for (honor, value) in values {
            if let Some(s) = o.state_of(&format!("StaticText{honor}")) {
                s.text = Some(value.to_string());
            }
        }
        if let Some(s) = o.state_of("SliderGameSpeed") {
            s.value = speed;
        }
    }

    /// `PopulateColorComboBox` for slot `slot`: "???" (random), then every
    /// colour no other slot has.
    fn colour_items(&self, slot: usize) -> (Vec<(String, [u8; 4])>, Vec<i32>) {
        let mut items = vec![(self.fetch_or("GUI:???", "???"), [255; 4])];
        let mut data = vec![-1];
        for (c, (name, value)) in self.colour_names.iter().enumerate() {
            let taken = self
                .slots
                .iter()
                .enumerate()
                .any(|(i, s)| i != slot && s.color == c as i32);
            if !taken {
                items.push((name.clone(), *value));
                data.push(c as i32);
            }
        }
        (items, data)
    }

    /// Where `positionStartSpotControls` puts a start spot's button on a
    /// map window `[x0, y0, x1, y1]` (creation resolution) for a button of
    /// `size`: the spot's place on the map drawn to fit the window
    /// (`findDrawPositions`), the button centred there, moved off any
    /// earlier button it lands inside.
    fn start_spot_positions(
        map: &MapEntry,
        window: [i32; 4],
        size: [i32; 2],
    ) -> Vec<Option<[i32; 2]>> {
        let (ww, wh) = (
            (window[2] - window[0]) as f32,
            (window[3] - window[1]) as f32,
        );
        let [lx, ly, hx, hy] = map.extent;
        let (ew, eh) = (hx - lx, hy - ly);
        let (ratio_w, ratio_h) = (ew / ww, eh / wh);
        let (ul, lr) = if ratio_w >= ratio_h {
            let ry = eh / ratio_w;
            let uly = ((wh - ry) / 2.0) as i32;
            ([0, uly], [(ew / ratio_w) as i32, wh as i32 - uly])
        } else {
            let rx = ew / ratio_h;
            let ulx = ((ww - rx) / 2.0) as i32;
            ([ulx, 0], [ww as i32 - ulx, (eh / ratio_h) as i32])
        };
        let (small_w, small_h) = ((lr[0] - ul[0]) as f32, (lr[1] - ul[1]) as f32);
        let mut placed: Vec<Option<[i32; 2]>> = Vec::new();
        for spot in &map.starts {
            let Some([px, py]) = *spot else {
                placed.push(None);
                continue;
            };
            let fx = (px - lx) / ew;
            let fy = (py - ly) / eh;
            let mut x = (fx * small_w) as i32 - size[0] / 2 + ul[0];
            let mut y = ((1.0 - fy) * small_h) as i32 - size[1] / 2 + ul[1];
            for [tx, ty] in placed.iter().flatten().copied() {
                if x > tx && x < tx + size[0] && y > ty && y < ty + size[1] {
                    let right = tx + size[0] - x;
                    let bottom = ty + size[1] - y;
                    if right < bottom {
                        x = tx + size[0] + 1;
                    } else if bottom < right {
                        y = ty + size[1] + 1;
                    } else {
                        x = tx + size[0] + 1;
                        y = ty + size[1] + 1;
                    }
                }
            }
            placed.push(Some([x, y]));
        }
        placed
            .into_iter()
            .map(|p| p.map(|[x, y]| [window[0] + x, window[1] + y]))
            .collect()
    }

    /// `positionStartSpots` in a layout: each of the map's start spots'
    /// buttons shown where the map puts it, the rest hidden.
    fn position_start_spots(layout: &mut Layout, map: Option<&MapEntry>, window_name: &str) {
        let window = layout.find(window_name).map(|i| layout.windows[i].rect);
        for slot in 0..MAX_SLOTS {
            let name = format!("ButtonMapStartPosition{slot}");
            let Some(i) = layout.find(&name) else {
                continue;
            };
            let r = layout.windows[i].rect;
            let size = [r[2] - r[0], r[3] - r[1]];
            let at = match (map, window) {
                (Some(map), Some(window)) => Self::start_spot_positions(map, window, size)
                    .get(slot)
                    .copied()
                    .flatten(),
                _ => None,
            };
            layout.state[i].position = at;
            layout.state[i].hidden = Some(at.is_none());
        }
    }

    /// The slots into the gadgets (`UpdateSlotList`,
    /// `updateMapStartSpots` and `updateSkirmishGameOptions`).
    fn sync(&mut self) {
        let map = self.maps.get(self.map).cloned();
        let map_preview = self.map_preview(map.as_ref());
        let preview = self.preview.and_then(|(_, size)| size).map(|_| ImageRef {
            texture: PREVIEW_TEXTURE,
            lo: [0.0, 0.0],
            hi: [1.0, 1.0],
        });
        let colours: Vec<_> = (0..MAX_SLOTS).map(|i| self.colour_items(i)).collect();
        let numbers: Vec<String> = (1..=MAX_SLOTS)
            .map(|n| self.fetch_or(&format!("NUMBER:{n}"), &n.to_string()))
            .collect();
        let speed_text = if self.game_speed > GREATER_NO_FPS_LIMIT {
            "--".to_owned()
        } else {
            format!("{:2}", self.game_speed)
        };
        let (cash, limited, speed) = (self.cash_choice, self.superweapons_limited, self.game_speed);
        let speed_default = speed == self.default_fps;
        let slots = self.slots.clone();
        let rows = self.map_rows();
        let labels: Vec<(String, [u8; 4])> = rows
            .iter()
            .map(|&k| (self.maps[k].label.clone(), [255, 255, 255, 255]))
            .collect();
        let selected = rows.iter().position(|&k| k == self.map);
        let user_maps = self.user_maps;
        if let Some(o) = &mut self.options {
            for (i, slot) in slots.iter().enumerate() {
                // `EnableAcceptControls`: the local slot's and a computer's
                // boxes take changes, an open or closed slot's do not.
                let enabled = i == 0 || slot.is_ai();
                let pick = |o: &mut Layout, name: &str, value: i32| {
                    if let Some(s) = o.state_of(name) {
                        s.disabled = !enabled;
                        if let Some(k) = s.item_data.iter().position(|&d| d == value) {
                            s.selected = Some(k);
                        }
                    }
                };
                if let Some(s) = o.state_of(&format!("ComboBoxColor{i}")) {
                    (s.items, s.item_data) = colours[i].clone();
                }
                pick(o, &format!("ComboBoxColor{i}"), slot.color);
                pick(
                    o,
                    &format!("ComboBoxPlayerTemplate{i}"),
                    slot.player_template,
                );
                pick(o, &format!("ComboBoxTeam{i}"), slot.team_number);
                if let Some(s) = o.state_of(&format!("ComboBoxPlayer{i}")) {
                    s.selected = s.item_data.iter().position(|&d| d == slot.state as i32);
                }
            }
            if let Some(s) = o.state_of("ComboBoxStartingCash") {
                s.selected = Some(cash);
            }
            if let Some(s) = o.state_of("CheckboxLimitSuperweapons") {
                s.checked = limited;
            }
            if let Some(s) = o.state_of("SliderGameSpeed") {
                s.value = speed;
            }
            if let Some(s) = o.state_of("StaticTextGameSpeed") {
                s.text = Some(speed_text);
                // `setFPSTextBox`: the default speed is shown disabled.
                s.disabled = speed_default;
            }
            if let Some(s) = o.state_of("TextEntryMapDisplay") {
                s.text = Some(map.as_ref().map(|m| m.label.clone()).unwrap_or_default());
            }
            if let Some(s) = o.state_of("MapWindow") {
                s.picture = preview;
                s.map_preview = Some(map_preview.clone());
            }
            Self::position_start_spots(o, map.as_ref(), "MapWindow");
            // `updateMapStartSpots`: a slot's number on its start spot.
            for i in 0..MAX_SLOTS {
                if let Some(s) = o.state_of(&format!("ButtonMapStartPosition{i}")) {
                    s.text = Some(String::new());
                }
            }
            let players = map.as_ref().map_or(0, |m| m.players);
            for (i, slot) in slots.iter().enumerate() {
                if slot.start_pos >= 0
                    && slot.start_pos < players
                    && slot.player_template > PLAYERTEMPLATE_MIN
                {
                    let name = format!("ButtonMapStartPosition{}", slot.start_pos);
                    if let Some(s) = o.state_of(&name) {
                        s.text = Some(numbers[i].clone());
                    }
                }
            }
        }
        if let Some(m) = &mut self.map_select {
            // `populateMapListbox`: a list of more than one column has the
            // map's battle-honor star in column 0 (none without
            // `SkirmishStats.ini`) and its name in the last column.
            let pad = m
                .find("ListboxMap")
                .map_or(0, |i| m.windows[i].columns.len().saturating_sub(1));
            if let Some(s) = m.state_of("ListboxMap") {
                s.items = labels
                    .into_iter()
                    .map(|(t, c)| (format!("{}{t}", "\t".repeat(pad)), c))
                    .collect();
                s.selected = selected;
            }
            if let Some(s) = m.state_of("RadioButtonSystemMaps") {
                s.checked = !user_maps;
            }
            if let Some(s) = m.state_of("RadioButtonUserMaps") {
                s.checked = user_maps;
            }
            if let Some(s) = m.state_of("WinMapPreview") {
                s.picture = preview;
                s.map_preview = Some(map_preview.clone());
            }
            Self::position_start_spots(m, map.as_ref(), "WinMapPreview");
        }
        if let Some(main) = &mut self.main {
            let single = matches!(self.screen, Screen::Main { single: true });
            let difficulty = self.screen == Screen::Difficulty;
            main.hide("MapBorder", !single);
            let load_replay = self.screen == Screen::LoadReplay;
            main.hide("MapBorder2", single || difficulty || load_replay);
            main.hide("MapBorder3", !load_replay);
            main.hide("MapBorder4", !difficulty);
            main.hide("StaticTextSelectDifficulty", !difficulty);
        }
        self.sync_challenge();
        self.sync_lan();
        self.sync_transitions();
    }

    /// The main menu's drop-down up now.
    fn drop_down(&self) -> Option<DropDown> {
        match self.screen {
            Screen::Main { single: false } => Some(DropDown::Main),
            Screen::Main { single: true } => Some(DropDown::Single),
            Screen::Difficulty => Some(DropDown::Difficulty),
            Screen::Lan(lan_shell::LanScreen::Multi) => Some(DropDown::Multi),
            Screen::LoadReplay => Some(DropDown::LoadReplay),
            _ => None,
        }
    }

    /// `MainMenuSystem`'s transitions as its drop-downs change: the one
    /// going flashes out (a `reverse` of its back group) and the one
    /// coming flashes in (`setGroup`).
    fn sync_transitions(&mut self) {
        let now = self.drop_down();
        let was = std::mem::replace(&mut self.drop_down, now);
        if was == now {
            return;
        }
        // The difficulty drop-down's side (`showSide`).
        let (side, side_long) = match self.faction_window {
            "WinFactionUSMedium" => ("US", "USA"),
            "WinFactionGLAMedium" => ("GLA", "GLA"),
            "WinFactionChinaMedium" => ("China", "China"),
            _ => ("Training", "Training"),
        };
        let returning = was.is_none() && now.is_some() && self.main_shown;
        self.main_shown |= now.is_some();
        let t = &mut self.transitions;
        match (was, now) {
            // `MainMenuInit` once more (a pushed menu popped): the emblems
            // and `WinGrowMarker` hidden, and `MainMenuUpdate`'s
            // `MainMenuDefaultMenuLogoFade`, the logo fading back in with
            // the buttons.
            (None, Some(DropDown::Main)) if returning => {
                t.reset_windows();
                t.set_group("MainMenuDefaultMenuLogoFade", false);
            }
            (Some(DropDown::Main), Some(DropDown::Single)) => {
                t.remove("MainMenuDefaultMenu", false);
                t.reverse("MainMenuDefaultMenuBack");
                t.set_group("MainMenuSinglePlayerMenu", false);
            }
            (Some(DropDown::Main), Some(DropDown::Multi)) => {
                t.remove("MainMenuDefaultMenu", false);
                t.reverse("MainMenuDefaultMenuBack");
                t.set_group("MainMenuMultiPlayerMenu", false);
            }
            (Some(DropDown::Single), Some(DropDown::Main)) => {
                t.remove("MainMenuSinglePlayerMenu", false);
                t.reverse("MainMenuSinglePlayerMenuBack");
                t.set_group("MainMenuDefaultMenu", false);
            }
            (Some(DropDown::Main), Some(DropDown::LoadReplay)) => {
                t.remove("MainMenuDefaultMenu", false);
                t.reverse("MainMenuDefaultMenuBack");
                t.set_group("MainMenuLoadReplayMenu", false);
            }
            (Some(DropDown::LoadReplay), Some(DropDown::Main)) => {
                t.remove("MainMenuLoadReplayMenu", false);
                t.reverse("MainMenuLoadReplayMenuBack");
                t.set_group("MainMenuDefaultMenu", false);
            }
            // `buttonLoad`: the drop-down flashes out as `SaveLoad.wnd`
            // comes up.
            (Some(DropDown::LoadReplay), None) => {
                t.reverse("MainMenuLoadReplayMenuBackTransition");
            }
            (Some(DropDown::Multi), Some(DropDown::Main)) => {
                t.remove("MainMenuMultiPlayerMenu", false);
                t.reverse("MainMenuMultiPlayerMenuReverse");
                t.set_group("MainMenuDefaultMenu", false);
            }
            (Some(DropDown::Single), Some(DropDown::Difficulty)) => {
                // The campaign button's emblem: its grow (`setGroup`, done
                // at once but for the challenge's) and the small one hidden.
                let faction = format!("MainMenuFaction{side}");
                t.set_group(&faction, false);
                if side != "Training" {
                    t.remove(&faction, true);
                }
                t.hide_window("MainMenu.wnd", &format!("WinFaction{side}"), true);
                t.reverse(&format!("MainMenuSinglePlayerMenuBack{side}"));
                t.set_group(&format!("MainMenuDifficultyMenu{side}"), false);
            }
            (Some(DropDown::Difficulty), Some(DropDown::Single)) => {
                // `diffReverseSide`.
                t.reverse(&format!("MainMenuDifficultyMenu{side}Back"));
                t.set_group(
                    &format!("MainMenuSinglePlayer{side_long}MenuFromDiff"),
                    false,
                );
            }
            // The main menu comes up (`MainMenuFade` and `MainMenuDefault
            // Menu` once the mouse moves; `MainMenuFade` is not ported).
            // The first time, `MainMenuInit` fades the display in from
            // black (`reverse("FadeWholeScreen")`), which the menu's
            // group waits behind.
            (_, Some(DropDown::Main)) => {
                if !returning && !self.faded_in {
                    self.faded_in = true;
                    t.reverse("FadeWholeScreen");
                }
                t.set_group("MainMenuDefaultMenu", false)
            }
            _ => {}
        }
    }

    /// `TheTransitionHandler->update` at the window manager's 30 updates a
    /// second, or once a draw for a scripted run, and the sounds started.
    fn step_transitions(&mut self) -> usize {
        let steps = if self.transitions_per_draw {
            1
        } else {
            let now = std::time::Instant::now();
            let (at, owed) = self.transition_clock.unwrap_or((now, 0.0));
            let owed = owed + (now - at).as_secs_f32() * SHELL_UPDATES_PER_SECOND;
            let steps = owed.floor().min(4.0);
            self.transition_clock = Some((now, (owed - steps).min(1.0)));
            steps as usize
        };
        // `TextTypeTransition::init` measures its text.
        if let Some(main) = &self.main {
            self.transitions.prime("MainMenu.wnd", main);
        }
        for _ in 0..steps {
            self.transitions.update();
            // `MainMenuUpdate`: an emblem that waited grows once the
            // transitions are done.
            if self.transitions.is_finished() {
                if let Some(side) = self.show_logo.take() {
                    self.transitions
                        .set_group(&format!("MainMenuFaction{side}"), false);
                }
            }
        }
        for sound in self.transitions.take_sounds() {
            self.sounds
                .push(ShellSound::Play(sound.as_bytes().to_vec()));
        }
        steps
    }

    /// `ChallengeMenuInit`'s and the callbacks' state of the general
    /// select: the generals with a start shown with their medallions
    /// (`setEnabledButtons`), the chosen one checked, the bio of the last
    /// general shown typing out (`setGeneralBio`, `updateBio`), and the
    /// play button once a general is chosen.
    fn sync_challenge(&mut self) {
        let Some(c) = &mut self.challenge else {
            return;
        };
        // The gadgets come up at once in place of `ChallengeMenuFade`.
        c.hide("GadgetParent", false);
        c.hide("ButtonPlay", self.general.is_none());
        for (i, g) in self.generals.iter().enumerate().take(NUM_GENERALS) {
            let Some(s) = c.state_of(&format!("GeneralPosition{i}")) else {
                continue;
            };
            s.hidden = Some(!g.shown);
            s.disabled = !g.shown;
            s.checked = self.general == Some(i);
            s.text = Some(String::new());
            let picture = if s.checked {
                g.selected
            } else if self.hovered == Some(i) {
                g.hilite
            } else {
                g.normal.map(|(r, _)| r)
            };
            s.picture = picture;
            // "image size keeps changing, so it'll drive the window size
            // directly": `winSetSize` in screen pixels, unscaled.
            if let Some((_, [w, _])) = g.normal {
                s.screen_size = Some([w as i32, w as i32]);
            }
        }
        let bio = self
            .bio
            .and_then(|(i, at)| Some((self.generals.get(i)?, at)));
        c.hide("GeneralsBioParent", bio.is_none());
        let Some((g, at)) = bio else {
            return;
        };
        if let Some(s) = c.state_of("BioPortrait") {
            s.picture = g.portrait;
        }
        // `updateBio(TELETYPE_SKIP)` each update: the lines fill in turn.
        let updates = (at.elapsed().as_secs_f32() * SHELL_UPDATES_PER_SECOND) as usize;
        let mut left = updates.saturating_mul(TELETYPE_SKIP);
        for (line, name) in g.bio.iter().zip([
            "BioNameEntry",
            "BioDOBEntry",
            "BioBirthplaceEntry",
            "BioStrategyEntry",
        ]) {
            let shown: String = line.chars().take(left).collect();
            left = left.saturating_sub(line.chars().count());
            if let Some(s) = c.state_of(name) {
                s.text = Some(shown);
            }
        }
    }

    /// `setGeneralBio`: the general's bio starts typing.
    fn set_general_bio(&mut self, general: Option<usize>) {
        if let Some(i) = general.filter(|&i| i < NUM_GENERALS) {
            self.bio = Some((i, std::time::Instant::now()));
        }
    }

    /// The general select's `GBM_MOUSE_ENTERING` and `GBM_MOUSE_LEAVING`:
    /// a general other than the chosen one shows its bio while the mouse
    /// is on it, the chosen one's after.
    fn hover_general(&mut self, cursor: [f32; 2], w: f32, h: f32) {
        if self.screen != Screen::Challenge {
            return;
        }
        let Some(c) = &self.challenge else {
            return;
        };
        let now = c.hit(cursor, w, h).and_then(|(i, _)| {
            c.windows[i]
                .name
                .strip_prefix("GeneralPosition")
                .and_then(|n| n.parse::<usize>().ok())
        });
        if now == self.hovered {
            return;
        }
        if self.hovered.is_some_and(|o| Some(o) != self.general) {
            self.set_general_bio(self.general);
        }
        if let Some(i) = now.filter(|&i| Some(i) != self.general) {
            self.set_general_bio(Some(i));
            // "special sound for Harvard"
            self.sounds
                .push(ShellSound::Play(b"GUILogoMouseOver".to_vec()));
        }
        self.hovered = now;
    }

    /// A campaign button: `setCampaign` and the difficulty drop-down.
    fn select_campaign(&mut self, campaign: &[u8], faction_window: &'static str) {
        self.campaign = campaign.to_vec();
        self.faction_window = faction_window;
        self.screen = Screen::Difficulty;
    }

    /// `prepareCampaignGame` and `setupGameStart`: the challenge's general
    /// select opens at the difficulty; a campaign starts its first
    /// mission.
    fn campaign_difficulty(&mut self, difficulty: i32) -> Option<Action> {
        if self.campaign.is_empty() {
            self.challenge_difficulty = difficulty;
            self.general = None;
            self.hovered = None;
            self.bio = None;
            self.intro_audio = Some(std::time::Instant::now());
            self.screen = Screen::Challenge;
            return None;
        }
        let game = self.campaigns.first(&self.campaign, difficulty)?;
        self.start_campaign(game)
    }

    /// `doGameStart`: the single player game at the shell's frame rate.
    fn start_campaign(&mut self, game: CampaignGame) -> Option<Action> {
        let map = self
            .campaigns
            .mission(&game)
            .map(|m| m.map_name.clone())
            .unwrap_or_default();
        let choice = Choice {
            game: SkirmishGame {
                game_info: GameInfo {
                    map,
                    ..GameInfo::default()
                },
                local_slot: 0,
            },
            fps: self.default_fps.max(15) as u32,
            campaign: Some(game.clone()),
            lan: None,
        };
        self.starting = true;
        self.campaign_load_screen(&game);
        Some(Action::Start(Box::new(choice)))
    }

    /// The single player game's load screen (`getLoadScreen`): the
    /// challenge's `ChallengeLoadScreen.wnd` for a challenge campaign,
    /// else `SinglePlayerLoadScreen.wnd`. Bink is not played: each comes up
    /// as it stands once its movie has run (`activatePiecesMinSpec` for
    /// the challenge's two generals, the campaign's background behind the
    /// finished movie), with the movie's name.
    pub fn campaign_load_screen(&mut self, game: &CampaignGame) {
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = None;
        let Some(campaign) = self.campaigns.campaign(game).cloned() else {
            return;
        };
        let Some(mission) = self.campaigns.mission(game).cloned() else {
            return;
        };
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        let movie = String::from_utf8_lossy(&mission.movie_label).into_owned();
        if campaign.is_challenge_campaign {
            let Some(mut layout) =
                Layout::load(fs, images, text, b"Window\\Menus\\ChallengeLoadScreen.wnd")
            else {
                return;
            };
            let generals = &self.campaigns.generals;
            let player = generals.by_campaign_name(&campaign.name);
            let opponent = generals.by_general_name(&mission.general_name);
            for (side, general) in [("Left", player), ("Right", opponent)] {
                let Some(g) = general else { continue };
                let portrait = images.find(fs, &g.bio_portrait_large);
                if let Some(s) = layout.state_of(&format!("Portrait{side}")) {
                    s.picture = portrait;
                    s.hidden = Some(false);
                }
                let fetch = |label: &[u8]| text.fetch_shown(label);
                for (window, label) in [
                    ("BioBigNameEntry", &g.bio_name),
                    ("BioNameEntry", &g.bio_name),
                    ("BioBirthplaceEntry", &g.bio_rank),
                    ("BioStrategyEntry", &g.bio_strategy),
                ] {
                    if let Some(s) = layout.state_of(&format!("{window}{side}")) {
                        s.text = Some(fetch(label));
                        s.hidden = Some(false);
                    }
                }
                for window in ["BioName", "BioBirthplace", "BioStrategy"] {
                    layout.hide(&format!("{window}{side}"), false);
                }
            }
            for window in [
                "CircleAlphaOuter",
                "CircleAlphaInner",
                "VersusBackdrop",
                "OverlayVs",
            ] {
                layout.hide(window, false);
            }
            self.load_screen = Some((layout, movie));
            return;
        }
        let Some(mut layout) = Layout::load(
            fs,
            images,
            text,
            b"Window\\Menus\\SinglePlayerLoadScreen.wnd",
        ) else {
            return;
        };
        // `init`: the objectives stay hidden (their animation was pulled
        // from the mission disk) and the campaign's picture is the
        // background.
        layout.hide("ObjectivesWin", true);
        layout.hide("Percent", true);
        let background: &[u8] = match campaign.name.to_ascii_lowercase().as_slice() {
            b"usa" => b"MissionLoad_USA",
            b"gla" => b"MissionLoad_GLA",
            b"china" => b"MissionLoad_China",
            _ => b"",
        };
        if let Some(picture) = images.find(fs, background) {
            if let Some(s) = layout.state_of("ParentSinglePlayerLoadScreen") {
                s.picture = Some(picture);
            }
        }
        self.load_screen = Some((layout, movie));
    }

    /// The general select's play: `setGeneralCampaign` of the chosen
    /// general at `TheChallengeGenerals`' difficulty.
    fn play_challenge(&mut self) -> Option<Action> {
        let general = self.general?;
        let game = self
            .campaigns
            .challenge(general, self.challenge_difficulty)?;
        self.general = None;
        self.start_campaign(game)
    }

    /// A scripted run's way into a campaign, a screen at a time, each a
    /// click on its button: the campaign's (`USA`, `GLA`, `China`, else
    /// the challenge's), the difficulty, then for the challenge the
    /// general and its play. The start ends the walk.
    pub fn script_campaign_step(
        &mut self,
        campaign: &str,
        difficulty: i32,
        general: usize,
    ) -> Option<Action> {
        match self.screen {
            Screen::Main { .. } => {
                let button = match campaign.to_ascii_lowercase().as_str() {
                    "usa" => "ButtonUSA",
                    "gla" => "ButtonGLA",
                    "china" => "ButtonChina",
                    _ => "ButtonChallenge",
                };
                if self.screen == (Screen::Main { single: false }) {
                    self.press("ButtonSinglePlayer");
                }
                self.press(button)
            }
            Screen::Difficulty => {
                let buttons = ["ButtonEasy", "ButtonMedium", "ButtonHard"];
                self.press(buttons[difficulty.clamp(0, 2) as usize])
            }
            Screen::Challenge if self.general.is_none() => {
                let action = self.press(&format!("GeneralPosition{general}"));
                // The mouse stays on the general and its bio has typed out.
                let typed = std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_secs(60))
                    .unwrap_or_else(std::time::Instant::now);
                self.bio = self.general.map(|i| (i, typed));
                action
            }
            Screen::Challenge => self.press("ButtonPlay"),
            _ => None,
        }
    }

    /// The scripted walk's screenshot suffix for the screen up.
    pub fn shot_name(&self) -> &'static str {
        match self.screen {
            Screen::Main { .. } => "setup",
            Screen::Difficulty => "setup-difficulty",
            Screen::Challenge if self.general.is_some() => "setup-general",
            Screen::Challenge => "setup-challenge",
            Screen::Options => "setup-options",
            Screen::MapSelect => "setup-maps",
            Screen::Lan(_) => "setup-lan",
            Screen::LoadReplay => "setup-loadreplay",
            Screen::Load => "setup-load",
            Screen::Replay => "setup-replay",
            Screen::Credits => "setup-credits",
        }
    }

    /// A click on the middle of the named window of the screen up.
    fn press(&mut self, name: &str) -> Option<Action> {
        let (w, h) = (800.0, 600.0);
        self.sync();
        let layout = self.layout()?;
        let i = layout.find(name)?;
        if !layout.visible(i) {
            return None;
        }
        let [x, y, rw, rh] = layout.rect(i, w, h);
        self.click([x + rw / 2.0, y + rh / 2.0], w, h)
    }

    /// The game as it stands: `TheSkirmishGameInfo` with its map, seed,
    /// cash and restriction.
    pub fn choice(&self) -> Option<Choice> {
        let map = self.maps.get(self.map)?;
        let game_info = GameInfo {
            slots: self.slots.clone(),
            map: map.file.as_bytes().to_vec(),
            seed: self.seed as i32,
            superweapon_restriction: u16::from(self.superweapons_limited),
            starting_cash: self.cash.get(self.cash_choice).copied().unwrap_or(10000),
            ..GameInfo::default()
        };
        // `reallyDoStart`: above the limit is unlimited, never under 15.
        let fps = match self.game_speed {
            s if s > GREATER_NO_FPS_LIMIT => 1000,
            s => s.max(15),
        };
        Some(Choice {
            game: SkirmishGame {
                game_info,
                local_slot: 0,
            },
            fps: fps as u32,
            campaign: None,
            lan: None,
        })
    }

    /// The textures the shell's images have loaded since the last call.
    pub fn take_hud_textures(&mut self) -> Vec<(u32, HudTexture)> {
        self.images
            .as_mut()
            .map(|i| std::mem::take(&mut i.new_textures))
            .unwrap_or_default()
    }

    /// Back to the main menu after a game (`TheShell->showShell`).
    pub fn back_to_menu(&mut self) {
        self.starting = false;
        self.message = None;
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = None;
        self.title_until = None;
        self.screen = Screen::Main { single: false };
        self.campaign.clear();
        self.general = None;
        self.hovered = None;
        self.bio = None;
        for layout in [
            &mut self.main,
            &mut self.options,
            &mut self.map_select,
            &mut self.challenge,
        ]
        .into_iter()
        .flatten()
        {
            layout.open = None;
        }
    }

    /// What `W3DDrawMapPreview` draws for `map` (`positionStartSpots`'
    /// `winSetUserData` and `positionAdditionalImages`).
    pub(crate) fn map_preview(&mut self, map: Option<&MapEntry>) -> MapPreview {
        match (&mut self.fs, &mut self.images) {
            (Some(fs), Some(images)) => map_preview(fs, images, map),
            _ => MapPreview::default(),
        }
    }

    /// The selected map's preview (`<map>.tga` beside it) when the
    /// selection has changed since the HUD was given one.
    pub fn preview_texture(&mut self) -> Option<HudTexture> {
        if self.preview.is_some_and(|(m, _)| m == self.map) {
            return None;
        }
        let file = self.maps.get(self.map)?.file.clone();
        let tga = format!("{}.tga", file.trim_end_matches(".map"));
        let mut bytes = Vec::new();
        let found = self
            .fs
            .as_mut()
            .is_some_and(|fs| matches!(fs.copy(tga.as_bytes(), &mut bytes), Ok(Some(_))));
        let picture = found
            .then(|| iron_dunes_formats::texture::decode_tga(&bytes).ok())
            .flatten()
            .map(|rgba| {
                let (w, h) = (rgba.width, rgba.height);
                let mut out = vec![0u8; w * h * 4];
                for y in 0..h {
                    let src = if rgba.top_down { y } else { h - 1 - y };
                    out[y * w * 4..(y + 1) * w * 4]
                        .copy_from_slice(&rgba.pixels[src * w * 4..(src + 1) * w * 4]);
                }
                for px in out.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                HudTexture {
                    width: w as u32,
                    height: h as u32,
                    rgba: out,
                }
            });
        self.preview = Some((self.map, picture.as_ref().map(|p| (p.width, p.height))));
        picture
    }

    fn layout(&self) -> Option<&Layout> {
        match self.screen {
            Screen::Main { .. } | Screen::Difficulty | Screen::LoadReplay => self.main.as_ref(),
            Screen::Load => self.save_menu.as_ref().map(|m| &m.layout),
            Screen::Replay => self.replay_menu.as_ref().map(|m| &m.layout),
            Screen::Credits => None,
            Screen::Options => self.options.as_ref(),
            Screen::MapSelect => self.map_select.as_ref(),
            Screen::Challenge => self.challenge.as_ref(),
            Screen::Lan(s) => self.lan_layout(s),
        }
    }

    fn layout_mut(&mut self) -> Option<&mut Layout> {
        match self.screen {
            Screen::Main { .. } | Screen::Difficulty | Screen::LoadReplay => self.main.as_mut(),
            Screen::Load => self.save_menu.as_mut().map(|m| &mut m.layout),
            Screen::Replay => self.replay_menu.as_mut().map(|m| &mut m.layout),
            Screen::Credits => None,
            Screen::Options => self.options.as_mut(),
            Screen::MapSelect => self.map_select.as_mut(),
            Screen::Challenge => self.challenge.as_mut(),
            Screen::Lan(s) => self.lan_layout_mut(s),
        }
    }

    /// `buttonLoad`: `SaveLoad.wnd` (`SaveLoadMenuFullScreenInit`) lists
    /// the saves to load.
    fn open_load(&mut self) {
        let (Some(layout), Some(dir)) = (&self.save_load, crate::save_menu::save_directory())
        else {
            return;
        };
        let text = self.text.clone();
        let label = move |l: &[u8]| match &text {
            Some(t) => t.fetch_shown(l),
            None => String::from_utf8_lossy(l).into_owned(),
        };
        self.save_menu = Some(crate::save_menu::SaveLoadMenu::open_load_only(
            layout.clone(),
            dir,
            label,
        ));
        self.screen = Screen::Load;
    }

    /// `buttonReplay`: `ReplayMenu.wnd` (`ReplayMenuInit`) lists the
    /// replays in the user's `Replays` directory.
    fn open_replays(&mut self) {
        let (Some(layout), Some(dir)) = (
            &self.replay_layout,
            iron_dunes_tools::lan_replay::default_replay_dir(),
        ) else {
            return;
        };
        let last = self.fetch_or("GUI:LastReplay", "Last Replay");
        // `TheMapCache->findMap`: the map's label by its lower-cased path.
        let maps: Vec<(String, String)> = self
            .maps
            .iter()
            .map(|m| (m.file.to_ascii_lowercase(), m.label.clone()))
            .collect();
        let label = move |map: &[u8]| {
            let wanted = String::from_utf8_lossy(map).to_ascii_lowercase();
            maps.iter()
                .find(|(f, _)| *f == wanted)
                .map(|(_, l)| l.clone())
        };
        let desktop = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Desktop"));
        let mut layout = layout.clone();
        // `ReplayMenuInit` hides `GadgetParent` for `ReplayMenuFade` to
        // show; without the fade it is up at once.
        layout.hide("GadgetParent", false);
        self.replay_menu = Some(crate::replay_menu::ReplayMenu::open(
            layout, dir, last, label, desktop,
        ));
        self.screen = Screen::Replay;
    }

    /// The replay list's request: back to the main menu, or a playback.
    fn replay_request(&mut self, request: Option<crate::replay_menu::Request>) -> Option<Action> {
        use crate::replay_menu::Request;
        match request? {
            Request::Close => {
                self.replay_menu = None;
                self.screen = Screen::Main { single: false };
                None
            }
            Request::Play(file) => {
                self.starting = true;
                // `GameLogic::getLoadScreen`: `GAME_REPLAY` loads behind
                // `ShellGameLoadScreen`.
                self.shell_game_load_screen();
                Some(Action::Replay(file))
            }
        }
    }

    /// The replay list's delete or copy question, in the message banner
    /// when `MessageBox.wnd` is missing: Enter answers yes, a click or
    /// Escape no.
    pub fn replay_question(&mut self) {
        let Some(confirm) = self.replay_menu.as_ref().and_then(|m| m.confirm) else {
            return;
        };
        let (title, body) = match confirm {
            crate::replay_menu::Confirm::Delete => ("GUI:DeleteFile", "GUI:AreYouSureDelete"),
            crate::replay_menu::Confirm::Copy => ("GUI:CopyReplay", "GUI:AreYouSureCopy"),
        };
        self.message = Some(format!("{}\n{}", self.fetch(title), self.fetch(body)));
    }

    /// A dismissed banner or message box answers the replay list's
    /// question.
    pub fn answer_replay(&mut self, yes: bool) {
        if let Some(m) = &mut self.replay_menu {
            m.answer(yes);
        }
    }

    /// The load list's request: its back button pops back to the main
    /// menu, a load starts the saved game.
    fn save_request(&mut self, request: Option<crate::save_menu::Request>) -> Option<Action> {
        use crate::save_menu::Request;
        match request? {
            Request::Close => {
                self.save_menu = None;
                self.screen = Screen::Main { single: false };
                None
            }
            Request::Load(file) => Some(Action::Load(file)),
            Request::Save { .. } => None,
        }
    }

    /// `CreditsMenuInit`: the shell map hidden, the credits from the top
    /// and their music.
    fn open_credits(&mut self) {
        let Some((credits, language)) = self.credits_data.clone() else {
            return;
        };
        let text = self.text.clone();
        let fetch = move |l: &[u8]| match &text {
            Some(t) => t.fetch_shown(l),
            None => String::from_utf8_lossy(l).into_owned(),
        };
        self.credits = Some(crate::credits::CreditsRoll::new(credits, language, fetch));
        self.sounds.push(ShellSound::Play(b"Credits".to_vec()));
        self.screen = Screen::Credits;
    }

    /// `CreditsMenuShutdown`: back to the main menu.
    fn close_credits(&mut self) {
        self.credits = None;
        self.screen = Screen::Main { single: false };
    }

    /// The options screen comes up: `SkirmishGameOptionsMenuInit` rolls
    /// the seed (`setSeed(GetTickCount())`).
    fn open_options(&mut self) {
        self.screen = Screen::Options;
        self.seed = self.fixed_seed.unwrap_or_else(tick_count);
    }

    /// The left button goes down at `p`. A push button that clicks as it
    /// comes up (all of the shell's) only goes down, with `GWM_LEFT_DOWN`'s
    /// `GUIClick`; any other gadget takes the click now.
    pub fn mouse_down(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        if self.starting || self.message.is_some() {
            return self.click(p, w, h);
        }
        self.sync();
        let held = self.layout().is_some_and(|l| {
            l.hit(p, w, h)
                .is_some_and(|(i, row)| row.is_none() && l.clicks_on_release(i))
        });
        if !held {
            return self.click(p, w, h);
        }
        self.sounds.push(ShellSound::Play(b"GUIClick".to_vec()));
        let layout = self.layout_mut()?;
        // Clicking off an open combo box's list closes it.
        layout.open = None;
        layout.push_down(p, w, h);
        None
    }

    /// The left button comes up at `p`: the held push button's
    /// `GBM_SELECTED` when the mouse is still on it.
    pub fn mouse_up(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        self.layout_mut()?.push_up(p, w, h)?;
        self.select(p, w, h, false)
    }

    /// The mouse moved to `p`: a held push button the mouse left comes up
    /// without clicking.
    pub fn mouse_moved(&mut self, p: [f32; 2], w: f32, h: f32) {
        if let Some(layout) = self.layout_mut() {
            layout.track(p, w, h);
        }
        self.hover_main(p, w, h);
    }

    /// `MainMenuSystem`'s `GBM_MOUSE_ENTERING` and `GBM_MOUSE_LEAVING` on
    /// the single player drop-down: a campaign, challenge or skirmish
    /// button's emblem grows while the mouse is on it (`setGroup` and
    /// `reverse` of `MainMenuFaction<side>`); while the transitions run
    /// (`dontAllowTransitions`) the entering one waits (`showLogo`).
    fn hover_main(&mut self, p: [f32; 2], w: f32, h: f32) {
        if self.screen != (Screen::Main { single: true }) {
            self.logo_hover = None;
            self.show_logo = None;
            return;
        }
        let now = self.main.as_ref().and_then(|m| {
            let (i, _) = m.hit(p, w, h)?;
            Some(match m.windows[i].name.as_str() {
                "ButtonChallenge" => "Training",
                "ButtonSkirmish" => "Skirmish",
                "ButtonUSA" => "US",
                "ButtonGLA" => "GLA",
                "ButtonChina" => "China",
                _ => return None,
            })
        });
        if now == self.logo_hover {
            return;
        }
        let busy = !self.transitions.is_finished();
        if let Some(old) = self.logo_hover {
            if busy {
                self.show_logo = None;
            } else {
                self.transitions.reverse(&format!("MainMenuFaction{old}"));
            }
        }
        if let Some(new) = now {
            if busy {
                self.show_logo = Some(new);
            } else {
                self.transitions
                    .set_group(&format!("MainMenuFaction{new}"), false);
            }
        }
        self.logo_hover = now;
    }

    /// A left click at `p` on a `w` by `h` window, down and up at once: the
    /// gadget's `GBM_SELECTED`, `GCM_SELECTED` or `GSM_SLIDER_TRACK` as the
    /// menus' system callbacks take them.
    pub fn click(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        // `dontAllowTransitions`: nothing more while the credits push.
        if self.starting || self.credits_pending {
            return None;
        }
        if self.message.take().is_some() {
            self.answer_replay(false);
            return None;
        }
        // The mouse is on the control before its button goes down
        // (`GBM_MOUSE_ENTERING` comes first), even when a script jumps the
        // cursor straight to the click.
        self.hover_general(p, w, h);
        self.hover_main(p, w, h);
        self.sync();
        self.select(p, w, h, true)
    }

    /// The gadget under `p` is selected; `sound` plays the click a push
    /// button or a combo box makes going down.
    fn select(&mut self, p: [f32; 2], w: f32, h: f32, sound: bool) -> Option<Action> {
        if self.starting || self.message.is_some() {
            return None;
        }
        // A push button clicks as it goes down, a combo box as it opens or
        // closes; a row of its list is silent (no `audioFeedback`).
        let click = self.layout().and_then(|l| {
            let (i, row) = l.hit(p, w, h)?;
            let kind = l.windows[i].kind.as_str();
            (kind == "PUSHBUTTON" || (kind == "COMBOBOX" && row.is_none())).then_some(())
        });
        if sound && click.is_some() {
            self.sounds.push(ShellSound::Play(b"GUIClick".to_vec()));
        }
        if self.screen == Screen::Replay {
            let m = self.replay_menu.as_mut()?;
            let (i, row) = m.layout.hit(p, w, h)?;
            let name = m.layout.windows[i].name.clone();
            let request = m.click(&name, row);
            let ask =
                self.replay_menu
                    .as_ref()
                    .and_then(|m| m.confirm)
                    .map(|c| Action::AskReplay {
                        delete: c == crate::replay_menu::Confirm::Delete,
                    });
            let action = self.replay_request(request).or(ask);
            self.sync();
            return action;
        }
        if self.screen == Screen::Load {
            let m = self.save_menu.as_mut()?;
            let (i, row) = m.layout.hit(p, w, h)?;
            let name = m.layout.windows[i].name.clone();
            let request = m.click(&name, row);
            let action = self.save_request(request);
            self.sync();
            return action;
        }
        let layout = self.layout_mut()?;
        let hit = layout.hit(p, w, h);
        let open = layout.open.take();
        let (i, row) = hit?;
        let name = layout.windows[i].name.clone();
        let kind = layout.windows[i].kind.clone();
        // A combo box opens and closes its list; a row of it chooses.
        if kind == "COMBOBOX" {
            match (open, row) {
                (Some(o), Some(item)) if o == i => {
                    let value = layout.state[i].item_data.get(item).copied();
                    self.combo_selected(&name, item, value);
                }
                (Some(o), _) if o == i => {}
                _ => {
                    let layout = self.layout_mut()?;
                    let selected = layout.state[i].selected.unwrap_or(0);
                    let shown = layout.windows[i].max_display;
                    layout.state[i].scroll = selected.saturating_sub(shown.saturating_sub(1));
                    layout.open = Some(i);
                }
            }
            self.sync();
            return None;
        }
        if kind == "HORZSLIDER" {
            let value = layout.slider_value_at(i, p[0], w, h);
            if name == "SliderGameSpeed" {
                self.game_speed = value;
            }
            self.sync();
            return None;
        }
        let action = match (self.screen, name.as_str()) {
            (Screen::Main { .. }, "ButtonSinglePlayer") => {
                self.screen = Screen::Main { single: true };
                None
            }
            (Screen::Main { .. }, "ButtonMultiplayer") => {
                self.screen = Screen::Lan(lan_shell::LanScreen::Multi);
                None
            }
            (Screen::Main { .. }, "ButtonSingleBack") => {
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Main { .. }, "ButtonSkirmish") => {
                self.open_options();
                None
            }
            (Screen::Main { .. }, "ButtonUSA") => {
                self.select_campaign(b"USA", "WinFactionUSMedium");
                None
            }
            (Screen::Main { .. }, "ButtonGLA") => {
                self.select_campaign(b"GLA", "WinFactionGLAMedium");
                None
            }
            (Screen::Main { .. }, "ButtonChina") => {
                self.select_campaign(b"China", "WinFactionChinaMedium");
                None
            }
            (Screen::Main { .. }, "ButtonChallenge") => {
                self.select_campaign(b"", "WinFactionTrainingMedium");
                None
            }
            (Screen::Difficulty, "ButtonEasy") => self.campaign_difficulty(0),
            (Screen::Difficulty, "ButtonMedium") => self.campaign_difficulty(1),
            (Screen::Difficulty, "ButtonHard") => self.campaign_difficulty(2),
            (Screen::Difficulty, "ButtonDiffBack") => {
                self.campaign.clear();
                self.screen = Screen::Main { single: true };
                None
            }
            (Screen::Challenge, general) if general.starts_with("GeneralPosition") => {
                // `GBM_SELECTED`: the general is chosen (the last one's
                // button unchecked) and the play button shows.
                if let Ok(i) = general["GeneralPosition".len()..].parse::<usize>() {
                    if i < NUM_GENERALS {
                        self.general = Some(i);
                        // The selection's audio: the general's preview.
                        if let Some(g) = self.generals.get(i) {
                            self.sounds
                                .push(ShellSound::Preview(g.preview_sound.clone()));
                        }
                    }
                }
                None
            }
            (Screen::Challenge, "ButtonPlay") => self.play_challenge(),
            (Screen::Challenge, "ButtonBack") => {
                // `TheShell->pop()`: the main menu comes back as it opens.
                self.general = None;
                self.campaign.clear();
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Main { .. }, "ButtonLoadReplay") => {
                self.screen = Screen::LoadReplay;
                None
            }
            (Screen::Main { .. }, "ButtonCredits") => {
                // `TheShell->push`: `MainMenuShutdown` reverses the
                // drop-down, and the push completes once that is done.
                if !self.credits_pending {
                    self.credits_pending = true;
                    self.transitions.reverse("MainMenuDefaultMenu");
                }
                None
            }
            (Screen::LoadReplay, "ButtonLoadReplayBack") => {
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::LoadReplay, "ButtonLoadGame") => {
                self.open_load();
                None
            }
            (Screen::LoadReplay, "ButtonReplay") => {
                self.open_replays();
                None
            }
            (Screen::Main { .. }, "ButtonExit") => Some(Action::Quit),
            (Screen::Main { .. }, "ButtonOptions") => Some(Action::Options),
            (Screen::Options, "ButtonBack") => {
                self.write_skirmish_preferences();
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Options, "ButtonSelectMap") => {
                self.map_before = self.map;
                self.screen = Screen::MapSelect;
                self.open_map_list();
                None
            }
            (Screen::Options, "ButtonStart") => {
                self.write_skirmish_preferences();
                self.start()
            }
            (Screen::Options, "CheckboxLimitSuperweapons") => {
                self.superweapons_limited = !self.superweapons_limited;
                None
            }
            (Screen::Options, spot) if spot.starts_with("ButtonMapStartPosition") => {
                if let Ok(position) = spot["ButtonMapStartPosition".len()..].parse::<i32>() {
                    self.start_spot_clicked(position, false);
                }
                None
            }
            (Screen::MapSelect, "ListboxMap") => {
                self.map_row_selected(row);
                None
            }
            (Screen::MapSelect, "RadioButtonSystemMaps") => {
                self.show_map_dir(false);
                None
            }
            (Screen::MapSelect, "RadioButtonUserMaps") => {
                self.show_map_dir(true);
                None
            }
            (Screen::MapSelect, "ButtonOK") => {
                self.accept_map();
                None
            }
            (Screen::MapSelect, "ButtonBack") => {
                self.map = self.map_before;
                self.screen = Screen::Options;
                None
            }
            (Screen::Lan(s), name) => self.lan_click(s, name, row),
            _ => None,
        };
        self.sync();
        action
    }

    /// A right click: `GBM_SELECTED_RIGHT` takes a start spot back.
    pub fn right_click(&mut self, p: [f32; 2], w: f32, h: f32) {
        let lan = self.screen == Screen::Lan(lan_shell::LanScreen::GameOptions);
        if self.starting || !(self.screen == Screen::Options || lan) {
            return;
        }
        self.sync();
        let Some(layout) = self.layout_mut() else {
            return;
        };
        layout.open = None;
        let Some((i, _)) = layout.hit(p, w, h) else {
            return;
        };
        let name = layout.windows[i].name.clone();
        if let Some(position) = name
            .strip_prefix("ButtonMapStartPosition")
            .and_then(|n| n.parse::<i32>().ok())
        {
            if lan {
                self.lan_start_spot(position, true);
            } else {
                self.start_spot_clicked(position, true);
            }
        }
        self.sync();
    }

    /// `populateMapListboxNoReset`'s rows for one directory: the maps by
    /// player count, then by display name without case; of the maps with
    /// one name and count (a set of names) the last by file; then those
    /// of the directory (`Maps\` or the user data's) with `multiplayer`
    /// and a name, but for the two broken Generals maps patch 1.03 hides.
    fn map_rows_of(&self, official: bool, multiplayer: bool) -> Vec<usize> {
        let mut rows: Vec<usize> = (0..self.maps.len()).collect();
        let key = |k: usize| {
            let m = &self.maps[k];
            (m.players, m.label.to_lowercase())
        };
        rows.sort_by(|&a, &b| {
            key(a)
                .cmp(&key(b))
                .then_with(|| self.maps[a].file.cmp(&self.maps[b].file))
        });
        let mut kept: Vec<usize> = Vec::with_capacity(rows.len());
        for k in rows {
            if kept.last().is_some_and(|&last| key(last) == key(k)) {
                kept.pop();
            }
            kept.push(k);
        }
        kept.retain(|&k| {
            let m = &self.maps[k];
            let file = m.file.to_ascii_lowercase();
            m.official == official
                && m.multiplayer == multiplayer
                && !m.label.is_empty()
                && file != "maps\\armored fury\\armored fury.map"
                && file != "maps\\scorched earth\\scorched earth.map"
        });
        kept
    }

    /// The map list's rows, as `SkirmishMapSelectMenuInit` fills it: the
    /// game's multiplayer maps, or the user data's maps (its other maps
    /// first, then its multiplayer ones).
    fn map_rows(&self) -> Vec<usize> {
        if self.user_maps {
            let mut rows = self.map_rows_of(false, false);
            rows.extend(self.map_rows_of(false, true));
            rows
        } else {
            self.map_rows_of(true, true)
        }
    }

    /// `populateMapListbox` selecting the game's map: its row, else the
    /// first (`selectionIndex` starts at 0, "always select *something*").
    /// The user list's second pass sets the selection again, so a map of
    /// its first pass loses it to row 0.
    fn select_map_row(&mut self) {
        let wanted = self.map_before;
        let last_pass = if self.user_maps {
            self.map_rows_of(false, true)
        } else {
            self.map_rows_of(true, true)
        };
        let rows = self.map_rows();
        self.map = if last_pass.contains(&wanted) {
            wanted
        } else {
            rows.first().copied().unwrap_or(wanted)
        };
    }

    /// `SkirmishMapSelectMenuInit`: the list of the game's map's directory
    /// (`m_isOfficial`).
    fn open_map_list(&mut self) {
        self.user_maps = self.maps.get(self.map_before).is_some_and(|m| !m.official);
        self.select_map_row();
    }

    /// `GBM_SELECTED` on `RadioButtonSystemMaps` or `RadioButtonUserMaps`.
    fn show_map_dir(&mut self, user: bool) {
        self.user_maps = user;
        self.select_map_row();
    }

    /// `GLM_SELECTED`: the preview follows the row's map.
    fn map_row_selected(&mut self, row: Option<usize>) {
        if let Some(k) = row.and_then(|r| self.map_rows().get(r).copied()) {
            self.map = k;
        }
    }

    /// The map list's OK: the map is chosen and every start spot cleared.
    fn accept_map(&mut self) {
        for slot in &mut self.slots {
            slot.start_pos = -1;
        }
        self.screen = Screen::Options;
    }

    /// `getNextSelectablePlayer`: the first slot from `start` with no start
    /// spot that is the local player's or a computer's.
    fn next_selectable_player(&self, start: usize) -> Option<usize> {
        (start..MAX_SLOTS)
            .find(|&j| self.slots[j].start_pos == -1 && (j == 0 || self.slots[j].is_ai()))
    }

    /// `handleStartPositionSelection`: a free spot (or none) is taken.
    fn select_start_position(&mut self, index: usize, position: i32) {
        if position == self.slots[index].start_pos {
            return;
        }
        if position < 0 {
            self.slots[index].start_pos = position;
            return;
        }
        let taken = (0..MAX_SLOTS).any(|i| i != index && self.slots[i].start_pos == position);
        if !taken {
            self.slots[index].start_pos = position;
        }
    }

    /// A start spot's button: a left click moves the spot's holder on to
    /// the next player still without one (or puts the first such player on
    /// an empty spot); a right click frees it.
    fn start_spot_clicked(&mut self, position: i32, right: bool) {
        let holder = (0..MAX_SLOTS).find(|&j| self.slots[j].start_pos == position);
        match holder {
            Some(j) if j == 0 || self.slots[j].is_ai() => {
                if right {
                    self.select_start_position(j, -1);
                } else {
                    let next = self.next_selectable_player(j + 1);
                    self.select_start_position(j, -1);
                    if let Some(next) = next {
                        self.select_start_position(next, position);
                    }
                }
            }
            Some(_) => {}
            None if !right => {
                let next = self.next_selectable_player(0).unwrap_or(0);
                self.select_start_position(next, position);
            }
            None => {}
        }
    }

    /// `GCM_SELECTED` of a combo box's row whose item data is `value`.
    fn combo_selected(&mut self, name: &str, item: usize, value: Option<i32>) {
        let slot_of = |prefix: &str| {
            name.strip_prefix(prefix)
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|&n| n < MAX_SLOTS)
        };
        if let Screen::Lan(_) = self.screen {
            return self.lan_combo_selected(name, item, value);
        }
        let value = value.unwrap_or(item as i32);
        if name == "ComboBoxStartingCash" {
            self.cash_choice = item.min(self.cash.len().saturating_sub(1));
        } else if let Some(i) = slot_of("ComboBoxPlayerTemplate") {
            // `handlePlayerTemplateSelection`.
            if value != self.slots[i].player_template {
                self.slots[i].set_player_template(value);
            }
        } else if let Some(i) = slot_of("ComboBoxColor") {
            // `handleColorSelection`: a colour another slot has is refused.
            let taken =
                value != -1 && (0..MAX_SLOTS).any(|j| j != i && self.slots[j].color == value);
            if !taken {
                self.slots[i].color = value;
            }
        } else if let Some(i) = slot_of("ComboBoxTeam") {
            self.slots[i].team_number = value;
        } else if let Some(i) = slot_of("ComboBoxPlayer").filter(|&i| i > 0) {
            // `handlePlayerSelection` -> `GameSlot::setState`.
            let Some(&(label, state)) = PLAYER_LABELS.get(item) else {
                return;
            };
            let name = self.fetch(label).encode_utf16().collect();
            set_state(&mut self.slots[i], state, name);
        }
    }

    /// A scripted run's fuller game: every seat the map has filled with
    /// computers of each difficulty in turn, and the players in two teams.
    pub fn script_seats(&mut self) {
        let seats = self.maps.get(self.map).map_or(2, |m| m.players) as usize;
        for i in 2..seats.min(MAX_SLOTS) {
            let item = 2 + (i % 3);
            self.combo_selected(&format!("ComboBoxPlayer{i}"), item, None);
        }
        if seats >= 4 {
            for i in 0..seats.min(MAX_SLOTS) {
                let team = (i * 2 / seats) as i32;
                self.combo_selected(&format!("ComboBoxTeam{i}"), 0, Some(team));
            }
        }
        self.sync();
    }

    /// The start: `startPressed`'s check that the map seats everyone, then
    /// the game, and the screen waits for the map.
    pub fn start(&mut self) -> Option<Action> {
        let players = self.slots.iter().filter(|s| s.is_occupied()).count() as i32;
        let seats = self.maps.get(self.map)?.players;
        if players > seats {
            let title = self.fetch_or("GUI:ErrorStartingGame", "Error starting game");
            let body = self.fetch_or("GUI:TooManyPlayers", "This map holds only %d players.");
            self.message = Some(format!(
                "{title}\n{}",
                body.replacen("%d", &seats.to_string(), 1)
            ));
            return None;
        }
        let choice = self.choice()?;
        self.starting = true;
        // `GameLogic::getLoadScreen`: a skirmish loads behind
        // `MultiPlayerLoadScreen`, the local player in slot 0.
        self.multiplayer_load_screen(&choice.game.game_info, 0);
        Some(Action::Start(Box::new(choice)))
    }

    /// A skirmish or LAN game starts: its `MultiPlayerLoadScreen` waits
    /// for the logic thread to resolve the random sides, colours and start
    /// spots ([`Self::resolve_load_screen`]), as retail's `startNewGame`
    /// does before `LoadScreen::init`; the shell stays up until then.
    pub fn multiplayer_load_screen(&mut self, _game: &GameInfo, local_slot: usize) {
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = Some(local_slot);
    }

    /// `MultiPlayerLoadScreen::init`: `MultiplayerLoadScreen.wnd` for a
    /// skirmish or LAN game. The local player's general
    /// (`TheChallengeGenerals`' portrait and bio name, else the faction's
    /// logo and display name) and its features; then each occupied slot in
    /// turn on the next row, its name, side and team in its house colour,
    /// its progress bar drawn in the colour's
    /// `LoadingBar_ProgressCenter<n>` (an AI's hidden); the rows past them
    /// hidden; the map preview with its start spots and supply and tech
    /// icons. `resolved` once `startNewGame` has saved each slot's
    /// original choices and resolved the random ones, so the slots show as
    /// `getApparentPlayerTemplateDisplayName` and `getApparentColor` show
    /// them.
    fn multiplayer_load_screen_as(&mut self, game: &GameInfo, local_slot: usize, resolved: bool) {
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = None;
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        let Some(mut layout) = Layout::load(
            fs,
            images,
            text,
            b"Window\\Menus\\MultiplayerLoadScreen.wnd",
        ) else {
            return;
        };
        let template = |index: i32| {
            usize::try_from(index)
                .ok()
                .and_then(|i| self.templates.get(i))
        };
        let local = game
            .slot(local_slot)
            .and_then(|s| template(s.player_template));
        let observer = self
            .templates
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(b"FactionObserver"));
        if let Some(pt) = local.or(observer) {
            let general = self.campaigns.generals.by_template_name(&pt.name);
            let (portrait, name) = match general {
                Some(g) => (
                    images.find(fs, &g.bio_portrait_large),
                    text.fetch_shown(&g.bio_name),
                ),
                None => {
                    let logo: &[u8] = match pt.name.as_slice() {
                        b"FactionAmerica" => b"SAFactionLogoLg_US",
                        b"FactionGLA" => b"SUFactionLogoLg_GLA",
                        b"FactionChina" => b"SNFactionLogoLg_China",
                        _ => b"",
                    };
                    (images.find(fs, logo), pt.display.clone())
                }
            };
            if let Some(s) = layout.state_of("LocalGeneralPortrait") {
                s.enabled_image = portrait;
            }
            let features: &[u8] = if pt.features.is_empty() {
                b"GUI:PlayerObserver"
            } else {
                &pt.features
            };
            if let Some(s) = layout.state_of("LocalGeneralFeatures") {
                s.text = Some(text.fetch_shown(features));
            }
            if let Some(s) = layout.state_of("LocalGeneralName") {
                s.text = Some(name);
            }
        }
        let mut row = 0;
        let mut local_row = None;
        for (index, slot) in (0..MAX_SLOTS).filter_map(|i| game.slot(i).map(|s| (i, s))) {
            if !slot.is_occupied() {
                continue;
            }
            if index == local_slot {
                local_row = Some(row);
            }
            let ally = local_ally(game, index, local_slot);
            let colour_index = match resolved {
                true if slot.orig_player_template == PLAYERTEMPLATE_MIN => -1,
                true if self.show_random.1 && !ally => slot.orig_color,
                _ => slot.color,
            };
            let colour = usize::try_from(colour_index)
                .ok()
                .and_then(|c| self.colour_names.get(c))
                .map(|(_, rgba)| *rgba);
            let bar = format!("LoadingBar_ProgressCenter{colour_index}");
            let house = images
                .find_sized(fs, bar.as_bytes())
                .map(|i| (bar.clone(), i))
                .or_else(|| {
                    images
                        .find_sized(fs, b"LoadingBar_Progress")
                        .map(|i| ("LoadingBar_Progress".to_owned(), i))
                });
            let progress = format!("ProgressLoad{row}");
            if let Some((name, image)) = house {
                layout.set_enabled_image(&progress, 6, &name, image);
            }
            if slot.is_ai() {
                layout.hide(&progress, true);
            }
            let hidden_random = resolved
                && self.show_random.0
                && slot.orig_player_template == PLAYERTEMPLATE_RANDOM
                && !ally;
            let observer = if resolved {
                slot.orig_player_template == PLAYERTEMPLATE_MIN
            } else {
                slot.player_template == PLAYERTEMPLATE_MIN
            };
            let side = match template(slot.player_template) {
                _ if hidden_random => text.fetch_shown(b"GUI:Random"),
                _ if observer => text.fetch_shown(b"GUI:Observer"),
                Some(t) => t.display.clone(),
                None => text.fetch_shown(b"GUI:Random"),
            };
            let team = text.fetch_shown(format!("Team:{}", slot.team_number + 1).as_bytes());
            for (window, shown) in [
                (format!("StaticTextPlayer{row}"), slot.name_text()),
                (format!("StaticTextSide{row}"), side),
                (format!("StaticTextTeam{row}"), team),
            ] {
                if let Some(s) = layout.state_of(&window) {
                    s.text = Some(shown);
                    if colour.is_some() {
                        s.text_color = colour;
                    }
                }
            }
            row += 1;
        }
        for hidden in row..MAX_SLOTS {
            for window in [
                "ProgressLoad",
                "StaticTextPlayer",
                "StaticTextSide",
                "StaticTextTeam",
            ] {
                layout.hide(&format!("{window}{hidden}"), true);
            }
        }
        // `m_mapPreview`: the game's map preview, its start spots placed
        // (`positionStartSpots`), when the shell has the map's preview.
        let wanted = String::from_utf8_lossy(&game.map)
            .replace('/', "\\")
            .to_ascii_lowercase();
        let map = self
            .maps
            .get(self.map)
            .filter(|m| {
                let file = m.file.replace('/', "\\").to_ascii_lowercase();
                wanted.ends_with(&file) || file.ends_with(&wanted)
            })
            .cloned();
        let preview = self.preview.and_then(|(_, size)| size).map(|_| ImageRef {
            texture: PREVIEW_TEXTURE,
            lo: [0.0, 0.0],
            hi: [1.0, 1.0],
        });
        if map.is_some() {
            if let Some(s) = layout.state_of("WinMapPreview") {
                s.map_preview = Some(map_preview(fs, images, map.as_ref()));
                s.picture = preview;
            }
        }
        Self::position_start_spots(&mut layout, map.as_ref(), "WinMapPreview");
        self.load_screen = Some((layout, String::new()));
        self.load_bar = local_row.map(|r| format!("ProgressLoad{r}"));
        self.load_local = Some(local_slot);
    }

    /// `LoadScreen::update(percent)`: the local player's bar
    /// (`processProgress` for `MultiPlayerLoadScreen`, `m_progressBar` for
    /// the shell's). Past 100 is the wait for the other players.
    pub fn set_load_progress(&mut self, percent: i32) {
        if !(0..=100).contains(&percent) {
            return;
        }
        let (Some((layout, _)), Some(bar)) = (&mut self.load_screen, &self.load_bar) else {
            return;
        };
        if let Some(s) = layout.state_of(bar) {
            s.value = percent;
        }
    }

    /// The game as `startNewGame` resolved it before `LoadScreen::init`
    /// (random sides, colours and start spots): `MultiPlayerLoadScreen`'s
    /// rows again, its progress kept.
    pub fn resolve_load_screen(&mut self, game: &GameInfo) {
        let Some(local) = self.load_local else {
            return;
        };
        let value = self.load_screen.as_mut().and_then(|(layout, _)| {
            let bar = self.load_bar.as_deref()?;
            layout.state_of(bar).map(|s| s.value)
        });
        self.multiplayer_load_screen_as(game, local, true);
        self.stats_game = (self.screen == Screen::Options).then(|| (game.clone(), local));
        if let Some(value) = value {
            self.set_load_progress(value);
        }
    }

    /// `populatePlayerInfo`'s skirmish record, once a skirmish the
    /// options screen started ends in victory or defeat after `frame`
    /// logic frames: `SkirmishStats.ini` read, counted and written, and
    /// the options' honors shown again.
    pub fn record_skirmish(&mut self, victory: bool, frame: u32) {
        let Some((game, local)) = self.stats_game.take() else {
            return;
        };
        let side = game
            .slot(local)
            .and_then(|s| usize::try_from(s.player_template).ok())
            .and_then(|i| self.templates.get(i))
            .map(|t| t.side.clone())
            .unwrap_or_default();
        let mut stats = crate::skirmish_stats::Stats::load();
        stats.record(&game, local, victory, frame, &side);
        stats.write();
        self.init_options();
    }

    /// `ShellGameLoadScreen::init`: `ShellGameLoadScreen.wnd`, its progress
    /// bar at 0. The first load of the run shows the title screen and the
    /// legal text for its first `TITLE_SECONDS` with the bar hidden
    /// (retail holds the load there; here the load goes on behind it).
    /// The port has no load progress to report, so the bar stays at 0.
    pub fn shell_game_load_screen(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FIRST_LOAD: AtomicBool = AtomicBool::new(true);
        self.load_screen = None;
        self.load_bar = Some("ProgressLoad".to_owned());
        self.load_local = None;
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        let Some(mut layout) =
            Layout::load(fs, images, text, b"Window\\Menus\\ShellGameLoadScreen.wnd")
        else {
            return;
        };
        if let Some(s) = layout.state_of("ProgressLoad") {
            s.value = 0;
        }
        if FIRST_LOAD.swap(false, Ordering::Relaxed) {
            if let Some(title) = images.find(fs, b"TitleScreen") {
                if let Some(s) = layout.state_of("ParentShellGameLoadScreen") {
                    s.enabled_image = Some(title);
                }
            }
            layout.hide("StaticTextLegal", false);
            layout.hide("ProgressLoad", true);
            self.title_until =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(TITLE_SECONDS));
        }
        self.load_screen = Some((layout, String::new()));
    }

    /// Enter: the screen's default button.
    pub fn enter(&mut self) -> Option<Action> {
        if self.message.take().is_some() {
            self.answer_replay(true);
            return None;
        }
        match self.screen {
            Screen::Main { .. } => {
                self.open_options();
                None
            }
            Screen::Difficulty => None,
            Screen::Options => self.start(),
            Screen::MapSelect => {
                self.accept_map();
                None
            }
            Screen::Challenge => self.play_challenge(),
            Screen::Lan(s) => self.lan_enter(s),
            Screen::LoadReplay | Screen::Credits | Screen::Replay => None,
            Screen::Load => {
                let request = self.save_menu.as_mut()?.key_enter();
                self.save_request(request)
            }
        }
    }

    /// Escape: the screen's back button, quitting from the main menu.
    pub fn escape(&mut self) -> Option<Action> {
        if self.message.take().is_some() {
            self.answer_replay(false);
            return None;
        }
        if let Some(layout) = self.layout_mut() {
            if layout.open.take().is_some() {
                return None;
            }
        }
        match self.screen {
            Screen::Main { single: true } | Screen::Options => {
                self.screen = Screen::Main { single: false };
            }
            Screen::Difficulty => {
                self.campaign.clear();
                self.screen = Screen::Main { single: true };
            }
            Screen::Challenge => {
                self.general = None;
                self.campaign.clear();
                self.screen = Screen::Main { single: false };
            }
            Screen::MapSelect => {
                self.map = self.map_before;
                self.screen = Screen::Options;
            }
            Screen::Main { single: false } => return Some(Action::Quit),
            Screen::Lan(s) => self.lan_escape(s),
            Screen::LoadReplay => self.screen = Screen::Main { single: false },
            Screen::Replay => {
                let request = self.replay_menu.as_mut().and_then(|m| m.escape());
                let action = self.replay_request(request);
                self.sync();
                return action;
            }
            Screen::Load => {
                let request = self.save_menu.as_mut().and_then(|m| m.escape());
                let action = self.save_request(request);
                self.sync();
                return action;
            }
            // `CreditsMenuInput`'s `KEY_ESC`: `TheShell->pop()`.
            Screen::Credits => self.close_credits(),
        }
        self.sync();
        None
    }

    /// The skirmish's or the LAN game's map list is up.
    fn in_map_select(&self) -> bool {
        matches!(
            self.screen,
            Screen::MapSelect | Screen::Lan(lan_shell::LanScreen::MapSelect)
        )
    }

    /// The arrow keys move the map list's selection.
    pub fn step(&mut self, d: i32, h: f32) {
        let rows = self.map_rows();
        if self.in_map_select() && !rows.is_empty() {
            let at = rows.iter().position(|&k| k == self.map).unwrap_or(0) as i32;
            self.map = rows[(at + d).clamp(0, rows.len() as i32 - 1) as usize];
            self.scroll_to_map(h);
        }
    }

    fn scroll_to_map(&mut self, h: f32) {
        let Some(map) = self.map_rows().iter().position(|&k| k == self.map) else {
            return;
        };
        let Some(m) = &mut self.map_select else {
            return;
        };
        let Some(i) = m.find("ListboxMap") else {
            return;
        };
        let rows = m.rows_shown(i, h * 1.6, h);
        let s = &mut m.state[i];
        if map < s.scroll {
            s.scroll = map;
        } else if map >= s.scroll + rows {
            s.scroll = map + 1 - rows;
        }
    }

    /// The wheel scrolls an open combo box's list or the map list.
    pub fn wheel(&mut self, notches: f32, h: f32) {
        let step = if notches > 0.0 { -1 } else { 1 };
        let map_select = self.in_map_select();
        let Some(layout) = self.layout_mut() else {
            return;
        };
        let target = layout
            .open
            .or_else(|| map_select.then(|| layout.find("ListboxMap")).flatten());
        let Some(i) = target else { return };
        let len = layout.state[i].items.len();
        let shown = if layout.open == Some(i) {
            layout.windows[i].max_display
        } else {
            layout.rows_shown(i, h * 1.6, h)
        };
        let s = &mut layout.state[i];
        s.scroll = (s.scroll as i32 + step).clamp(0, len.saturating_sub(shown) as i32) as usize;
    }

    pub fn draw(&mut self, frame: &mut HudFrame, w: f32, h: f32, cursor: [f32; 2]) {
        if !self.starting && self.message.is_none() {
            self.hover_general(cursor, w, h);
        }
        // "Choose your general." some updates after the select opens.
        let since = self.intro_audio.map(|at| at.elapsed().as_secs_f32());
        if self.screen != Screen::Challenge {
            self.intro_audio = None;
        } else if since.is_some_and(|s| s * SHELL_UPDATES_PER_SECOND >= INTRO_AUDIO_UPDATES) {
            self.intro_audio = None;
            self.sounds
                .push(ShellSound::Play(b"Taunts_GCAnnouncer01".to_vec()));
        }
        self.sync();
        frame.rect(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 1.0]);
        if self
            .title_until
            .is_some_and(|until| std::time::Instant::now() >= until)
        {
            self.title_until = None;
            if let Some((layout, _)) = &mut self.load_screen {
                layout.hide("ProgressLoad", false);
            }
        }
        if let Some((layout, movie)) = self.load_screen.as_ref().filter(|_| self.starting) {
            layout.draw(frame, w, h, [-1.0, -1.0]);
            // The movie's place: Bink is not played.
            if !movie.is_empty() {
                let scale = 1.5 * h / 800.0;
                let line = format!("MOVIE {movie} SKIPPED");
                let tw = HudFrame::text_width(&line, scale);
                frame.text((w - tw) / 2.0, h * 0.06, scale, &line, [1.0, 1.0, 1.0, 0.8]);
            }
            return;
        }
        // `MainMenuUpdate`: the shutdown completes once the transitions
        // are done, and the shell pushes the credits.
        if self.credits_pending && self.transitions.is_finished() {
            self.credits_pending = false;
            self.open_credits();
            self.sync();
        }
        // `CreditsMenuUpdate`: the credits move a shell update at a time
        // over black (`showShellMap(FALSE)`), and pop back when done.
        if self.screen == Screen::Credits {
            let steps = self.step_transitions();
            if let Some(layout) = &self.credits_layout {
                layout.draw(frame, w, h, [-1.0, -1.0]);
            }
            if let Some(roll) = &mut self.credits {
                for _ in 0..steps {
                    roll.update(w as i32, h as i32);
                }
                roll.draw(frame, w, h);
            }
            if self.credits.as_ref().is_none_or(|r| r.is_finished()) {
                self.close_credits();
                self.sync();
            }
            return;
        }
        // The shell map stands behind every menu; its stand-in is the main
        // menu's backdrop.
        if !matches!(
            self.screen,
            Screen::Main { .. } | Screen::Difficulty | Screen::LoadReplay
        ) {
            if let Some(main) = &self.main {
                if let Some(parent) = main.find("MainMenuParent") {
                    let mut only = main.clone();
                    for (k, s) in only.state.iter_mut().enumerate() {
                        s.hidden = Some(k != parent);
                    }
                    only.draw(frame, w, h, [-1.0, -1.0]);
                }
            }
        }
        // The map list comes up over the options screen, which hides what
        // it would cover (`showSkirmishGameOptionsUnderlyingGUIElements`).
        let under = match self.screen {
            Screen::MapSelect => self.options.as_ref(),
            Screen::Lan(lan_shell::LanScreen::MapSelect) => {
                self.lan_layout(lan_shell::LanScreen::GameOptions)
            }
            _ => None,
        };
        if let Some(options) = under {
            let mut under = options.clone();
            under.open = None;
            for name in UNDER_MAP_SELECT {
                under.hide(name, true);
            }
            for slot in 0..MAX_SLOTS {
                for kind in ["Team", "Color", "PlayerTemplate"] {
                    under.hide(&format!("ComboBox{kind}{slot}"), true);
                }
            }
            for name in ["ButtonReset", "ButtonBack"] {
                if let Some(s) = under.state_of(name) {
                    s.disabled = true;
                }
            }
            under.draw(frame, w, h, [-1.0, -1.0]);
        }
        let busy = self.starting || self.message.is_some();
        let cursor = if busy { [-1.0, -1.0] } else { cursor };
        self.step_transitions();
        let main_up = self.drop_down().is_some();
        match self.layout() {
            Some(layout) if main_up => {
                // The transitions own their windows' hiding while they run,
                // and draw over the menu.
                let mut shown = layout.clone();
                self.transitions.apply_hides("MainMenu.wnd", &mut shown);
                shown.draw(frame, w, h, cursor);
                self.transitions.draw("MainMenu.wnd", &shown, frame, w, h);
            }
            Some(layout) => layout.draw(frame, w, h, cursor),
            None => {
                // No shell layouts: the game's files were not found or
                // not read. Say why and what to do.
                let lines = crate::install_discovery::missing_game_lines();
                for (k, line) in lines.iter().enumerate() {
                    let (scale, colour) = if k == 0 {
                        (2.0, [1.0, 0.3, 0.3, 1.0])
                    } else {
                        (1.5, [1.0, 1.0, 1.0, 1.0])
                    };
                    frame.text(40.0, 40.0 + 24.0 * k as f32, scale, line, colour);
                }
            }
        }
        let banner = if self.starting {
            Some(
                lan_shell::catch_up_text()
                    .unwrap_or_else(|| self.fetch_or("GUI:LoadingMapPleaseWait", "Loading...")),
            )
        } else {
            self.message.clone()
        };
        if let Some(text) = banner {
            let scale = 2.0 * h / 800.0;
            let lines: Vec<&str> = text.lines().collect();
            let tall = 60.0 * scale + 12.0 * scale * lines.len().saturating_sub(1) as f32;
            frame.rect(0.0, (h - tall) / 2.0, w, tall, [0.0, 0.0, 0.0, 0.8]);
            for (k, line) in lines.iter().enumerate() {
                let tw = HudFrame::text_width(line, scale);
                let y = (h - tall) / 2.0 + 26.0 * scale + 12.0 * scale * k as f32;
                frame.text((w - tw) / 2.0, y, scale, line, [1.0, 1.0, 1.0, 1.0]);
            }
        }
    }
}

/// `GameSlot::setState` from the menu: a change between a computer and
/// anything else clears the colour, start spot, side and team to random
/// and none; a computer keeps its name as its state's label.
fn set_state(slot: &mut GameSlot, state: SlotState, name: Vec<u16>) {
    let ai = |s: SlotState| {
        matches!(
            s,
            SlotState::EasyAi | SlotState::MedAi | SlotState::BrutalAi
        )
    };
    if !(slot.is_ai() && ai(state)) {
        slot.color = -1;
        slot.start_pos = -1;
        slot.player_template = PLAYERTEMPLATE_RANDOM;
        slot.team_number = -1;
    }
    slot.state = state;
    slot.is_accepted = true;
    slot.has_map = true;
    slot.name = name;
}

/// `GUI:StartingMoneyFormat` (`$%u`) of an amount.
fn money(format: &str, amount: u32) -> String {
    match ["%u", "%d", "%i"].into_iter().find(|f| format.contains(f)) {
        Some(f) => format.replacen(f, &amount.to_string(), 1),
        None => amount.to_string(),
    }
}

/// `populateSkirmishBattleHonors`' list of medals: each earned one in
/// white, else in `InsertBattleHonor`'s disabled grey, a spacer row (an
/// empty 10 by 10 image) above each row of six.
fn battle_honor_rows(
    cells: [[(&'static str, bool); 6]; 2],
    mut find: impl FnMut(&str) -> Option<ImageRef>,
) -> Vec<crate::wnd::ImageRow> {
    const DISABLED: [u8; 4] = [80, 80, 80, 255];
    let spacer = || crate::wnd::ImageRow {
        cells: vec![(0, None, [10, 10], [255; 4])],
        scaled: false,
    };
    let medals = |row: [(&'static str, bool); 6],
                  find: &mut dyn FnMut(&str) -> Option<ImageRef>| {
        crate::wnd::ImageRow {
            cells: row
                .iter()
                .enumerate()
                .map(|(column, (n, earned))| {
                    let tint = if *earned { [255; 4] } else { DISABLED };
                    (column, find(n), [40, 41], tint)
                })
                .collect(),
            scaled: true,
        }
    };
    let [first, second] = cells;
    vec![
        spacer(),
        medals(first, &mut find),
        spacer(),
        medals(second, &mut find),
    ]
}

/// `setEnabledButtons`' and `setGeneralBio`'s look of each challenge
/// general: shown when it starts enabled, its player template's medallions
/// (the button's size is the normal one's width, square), its small
/// portrait and its bio's name, rank, branch and strategy.
fn general_buttons(
    fs: &mut FileSystem,
    images: &mut ImageLoader,
    data: &GameData,
    campaigns: &Campaigns,
    fetch: impl Fn(&[u8]) -> String,
) -> Vec<GeneralButton> {
    campaigns
        .generals
        .position
        .iter()
        .map(|g| {
            let template =
                data.player_templates.templates.iter().find(|t| {
                    data.name_keys.key_to_name(t.name_key) == Some(&g.player_template_name)
                });
            let (normal, hilite, selected) = match template {
                Some(t) => (
                    images.find_sized(fs, &t.medallion_normal),
                    images.find(fs, &t.medallion_hilite),
                    images.find(fs, &t.medallion_selected),
                ),
                None => (None, None, None),
            };
            let portrait = images.find(fs, &g.bio_portrait_small);
            GeneralButton {
                shown: g.starts_enabled,
                normal,
                hilite,
                selected,
                portrait,
                bio: [&g.bio_name, &g.bio_rank, &g.bio_branch, &g.bio_strategy]
                    .map(|label| fetch(label)),
                preview_sound: g.preview_sound.clone(),
            }
        })
        .collect()
}

/// `isSlotLocalAlly`: the local slot, a slot on its team, or any slot
/// when the local player observes.
fn local_ally(game: &GameInfo, index: usize, local: usize) -> bool {
    let (Some(slot), Some(us)) = (game.slot(index), game.slot(local)) else {
        return false;
    };
    index == local
        || (slot.team_number == us.team_number && slot.team_number >= 0)
        || us.orig_player_template == PLAYERTEMPLATE_MIN
}

fn folder_name(file: &str) -> String {
    file.rsplit(['\\', '/']).nth(1).unwrap_or(file).to_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn setup() -> Setup {
        let mut s = Setup::new(None, None, None, "FactionChina", "FactionGLA", 1, 7);
        s.maps = ["Alpha", "Bravo", "Tournament Desert"]
            .iter()
            .map(|n| MapEntry {
                file: format!("maps\\{0}\\{0}.map", n.to_lowercase()),
                label: (*n).into(),
                players: 2,
                extent: [0.0, 0.0, 1000.0, 500.0],
                starts: vec![Some([100.0, 250.0]), Some([900.0, 250.0])],
                official: true,
                multiplayer: true,
                supply: Vec::new(),
                tech: Vec::new(),
            })
            .collect();
        s.colour_names = vec![("Gold".into(), [255; 4]), ("Red".into(), [255; 4])];
        s
    }

    #[test]
    fn the_map_list_orders_by_players_then_name_and_splits_user_maps() {
        let mut s = setup();
        let entry = |file: &str, label: &str, players, official, multiplayer| MapEntry {
            file: file.into(),
            label: label.into(),
            players,
            extent: [0.0, 0.0, 1000.0, 500.0],
            starts: Vec::new(),
            official,
            multiplayer,
            supply: Vec::new(),
            tech: Vec::new(),
        };
        s.maps = vec![
            entry(r"maps\zulu\zulu.map", "Zulu", 2, true, true),
            entry(r"maps\big\big.map", "Big", 4, true, true),
            entry(r"maps\alpha\alpha.map", "alpha", 2, true, true),
            entry(r"maps\solo\solo.map", "Solo", 1, true, false),
            entry(
                r"maps\scorched earth\scorched earth.map",
                "Scorched",
                2,
                true,
                true,
            ),
            entry(r"userdata\maps\b\b.map", "Mine", 2, false, true),
            entry(r"userdata\maps\a\a.map", "Mine", 2, false, true),
            entry(r"userdata\maps\one\one.map", "One", 1, false, false),
        ];
        let labels = |s: &Setup| -> Vec<String> {
            s.map_rows()
                .iter()
                .map(|&k| s.maps[k].file.clone())
                .collect()
        };
        s.user_maps = false;
        assert_eq!(
            labels(&s),
            [
                r"maps\alpha\alpha.map",
                r"maps\zulu\zulu.map",
                r"maps\big\big.map"
            ]
        );
        // The user list: its other maps, then its multiplayer ones, a
        // repeated name keeping the last file.
        s.user_maps = true;
        assert_eq!(
            labels(&s),
            [r"userdata\maps\one\one.map", r"userdata\maps\b\b.map"]
        );
    }

    #[test]
    fn a_load_screen_ally_is_us_our_team_or_anyone_when_we_observe() {
        let mut game = GameInfo::default();
        for (i, team) in [(0, 1), (1, 1), (2, -1), (3, 2)] {
            if let Some(slot) = game.slot_mut(i) {
                slot.team_number = team;
            }
        }
        assert!(local_ally(&game, 0, 0));
        assert!(local_ally(&game, 1, 0));
        assert!(!local_ally(&game, 2, 0));
        assert!(!local_ally(&game, 3, 0));
        if let Some(us) = game.slot_mut(0) {
            us.orig_player_template = PLAYERTEMPLATE_MIN;
        }
        assert!(local_ally(&game, 3, 0));
    }

    #[test]
    fn the_choice_is_the_slots_map_cash_and_restriction() {
        let mut s = setup();
        s.map = 1;
        s.combo_selected("ComboBoxPlayerTemplate0", 2, Some(4));
        s.combo_selected("ComboBoxPlayer1", 4, None);
        s.combo_selected("ComboBoxColor0", 2, Some(1));
        // Slot 0 has red: slot 1 cannot take it.
        s.combo_selected("ComboBoxColor1", 1, Some(1));
        s.combo_selected("ComboBoxTeam1", 1, Some(0));
        s.superweapons_limited = true;
        let Some(Action::Start(choice)) = s.start() else {
            panic!("a start");
        };
        let info = &choice.game.game_info;
        assert_eq!(info.map, b"maps\\bravo\\bravo.map");
        assert_eq!(info.seed, 7);
        assert_eq!(info.superweapon_restriction, 1);
        assert_eq!(info.starting_cash, 10000);
        assert_eq!(info.slots[0].player_template, 4);
        assert_eq!(info.slots[0].color, 1);
        assert_eq!(info.slots[1].state, SlotState::BrutalAi);
        assert_eq!(info.slots[1].color, -1);
        assert_eq!(info.slots[1].team_number, 0);
        assert_eq!(choice.fps, 30);
        assert!(s.starting);
    }

    #[test]
    fn more_opponents_copy_slot_one_and_leave_the_rest_closed() {
        let s = setup().with_opponents(3);
        for i in 1..=3 {
            assert_eq!(s.slots[i], s.slots[1], "slot {i}");
        }
        assert_eq!(s.slots[1].state, SlotState::MedAi);
        assert_eq!(s.slots[4].state, SlotState::Closed);
        assert_eq!(setup().with_opponents(1).slots[2].state, SlotState::Closed);
    }

    #[test]
    fn without_flags_the_slots_and_map_are_retails_defaults() {
        let mut s = setup();
        s.map = 2;
        let s = s.with_retail_defaults();
        assert_eq!(s.slots[0].state, SlotState::Player);
        assert_eq!(s.slots[0].player_template, PLAYERTEMPLATE_RANDOM);
        assert_eq!(s.slots[1].state, SlotState::EasyAi);
        assert_eq!(s.slots[1].player_template, PLAYERTEMPLATE_RANDOM);
        for slot in &s.slots[2..] {
            assert_eq!(slot.state, SlotState::Open);
        }
        // `getDefaultMap`: the first by path.
        assert_eq!(s.maps[s.map].label, "Alpha");
    }

    #[test]
    fn a_computer_made_from_a_closed_slot_starts_random() {
        let mut s = setup();
        s.slots[2].team_number = 3;
        s.combo_selected("ComboBoxPlayer2", 2, None);
        assert_eq!(s.slots[2].state, SlotState::EasyAi);
        assert_eq!(s.slots[2].team_number, -1);
        assert_eq!(s.slots[2].player_template, PLAYERTEMPLATE_RANDOM);
        s.slots[2].team_number = 1;
        // Computer to computer keeps the slot's choices.
        s.combo_selected("ComboBoxPlayer2", 4, None);
        assert_eq!(s.slots[2].team_number, 1);
        // Three players do not fit a two-player map.
        assert_eq!(s.start(), None);
        assert!(s.message.is_some());
    }

    #[test]
    fn start_spots_pass_between_the_players_without_one() {
        let mut s = setup();
        s.start_spot_clicked(1, false);
        assert_eq!((s.slots[0].start_pos, s.slots[1].start_pos), (1, -1));
        // Clicking the local player's spot hands it to the next player.
        s.start_spot_clicked(1, false);
        assert_eq!((s.slots[0].start_pos, s.slots[1].start_pos), (-1, 1));
        s.start_spot_clicked(0, false);
        assert_eq!(s.slots[0].start_pos, 0);
        s.start_spot_clicked(0, true);
        assert_eq!(s.slots[0].start_pos, -1);
        s.accept_map();
        assert!(s.slots.iter().all(|slot| slot.start_pos == -1));
    }

    #[test]
    fn start_spots_sit_on_the_fitted_map() {
        let s = setup();
        // A 2:1 map in a square window is drawn across its middle.
        let at = Setup::start_spot_positions(&s.maps[0], [100, 100, 300, 300], [10, 10]);
        assert_eq!(at, vec![Some([115, 195]), Some([275, 195])]);
    }

    #[test]
    fn the_general_select_announces_itself_once_after_twenty_updates() {
        let mut s = setup();
        s.screen = Screen::Challenge;
        s.intro_audio = Some(std::time::Instant::now());
        let mut frame = HudFrame::new(800.0, 600.0, false);
        s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
        assert!(s.sounds.is_empty());
        // Eighteen updates: the fade has run, the count is not there.
        s.intro_audio = Some(std::time::Instant::now() - std::time::Duration::from_millis(600));
        s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
        assert!(s.sounds.is_empty());
        s.intro_audio = Some(std::time::Instant::now() - std::time::Duration::from_millis(700));
        s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
        s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
        assert_eq!(
            s.sounds,
            [ShellSound::Play(b"Taunts_GCAnnouncer01".to_vec())]
        );
    }

    #[test]
    fn escape_walks_back_to_the_main_menu_then_quits() {
        let mut s = setup();
        s.screen = Screen::MapSelect;
        s.map_before = 0;
        s.map = 2;
        assert_eq!(s.escape(), None);
        assert_eq!((s.screen, s.map), (Screen::Options, 0));
        assert_eq!(s.escape(), None);
        assert_eq!(s.screen, Screen::Main { single: false });
        assert_eq!(s.escape(), Some(Action::Quit));
    }

    #[test]
    fn the_load_drop_down_and_the_credits_back_out_to_the_main_menu() {
        use iron_dunes_data::credits::{Credits, CreditsLine, CREDIT_STYLE_TITLE};
        let mut s = setup();
        s.screen = Screen::LoadReplay;
        assert_eq!(s.drop_down(), Some(DropDown::LoadReplay));
        assert_eq!(s.escape(), None);
        assert_eq!(s.screen, Screen::Main { single: false });
        // `CreditsMenuInit` with a line, then ESC pops it.
        let mut credits = Credits::default();
        credits.lines.push(CreditsLine {
            style: CREDIT_STYLE_TITLE,
            text: b"Title".to_vec(),
            second_text: Vec::new(),
            use_second: false,
            done: false,
        });
        s.credits_data = Some((credits, Default::default()));
        s.open_credits();
        assert_eq!(s.screen, Screen::Credits);
        assert_eq!(s.shot_name(), "setup-credits");
        assert_eq!(s.escape(), None);
        assert_eq!(s.screen, Screen::Main { single: false });
        assert!(s.credits.is_none());
    }

    fn with_campaigns(mut s: Setup) -> Setup {
        use iron_dunes_data::campaign::{Campaign, Mission};
        let campaign = |name: &str, map: &str| Campaign {
            name: name.into(),
            first_mission: b"mission01".to_vec(),
            missions: vec![Mission {
                name: b"mission01".to_vec(),
                map_name: map.into(),
                ..Mission::default()
            }],
            ..Campaign::default()
        };
        s.campaigns.manager.campaigns = vec![
            campaign("usa", "maps\\md_usa01\\md_usa01.map"),
            campaign("challenge_3", "maps\\gc_tankgeneral\\gc_tankgeneral.map"),
        ];
        s.campaigns.generals.position[3].campaign = b"CHALLENGE_3".to_vec();
        s.campaigns.generals.position[3].starts_enabled = true;
        s
    }

    #[test]
    fn a_campaign_starts_its_first_mission_at_the_difficulty_chosen() {
        let mut s = with_campaigns(setup());
        s.select_campaign(b"USA", "WinFactionUSMedium");
        assert_eq!(s.screen, Screen::Difficulty);
        let Some(Action::Start(choice)) = s.campaign_difficulty(0) else {
            panic!("a start");
        };
        let game = choice.campaign.expect("a campaign");
        assert_eq!((game.campaign.as_slice(), game.mission), (&b"USA"[..], 0));
        assert_eq!((game.difficulty, game.general), (0, None));
        assert_eq!(choice.game.game_info.map, b"maps\\md_usa01\\md_usa01.map");
        assert!(s.starting);
    }

    #[test]
    fn the_challenge_difficulty_opens_the_general_select() {
        let mut s = with_campaigns(setup());
        s.select_campaign(b"", "WinFactionTrainingMedium");
        assert_eq!(s.campaign_difficulty(2), None);
        assert_eq!(s.screen, Screen::Challenge);
        // Nothing to play until a general is chosen.
        assert_eq!(s.play_challenge(), None);
        s.general = Some(3);
        let Some(Action::Start(choice)) = s.enter() else {
            panic!("a start");
        };
        let game = choice.campaign.expect("a campaign");
        assert_eq!(game.campaign, b"CHALLENGE_3");
        assert_eq!((game.difficulty, game.general), (2, Some(3)));
    }

    #[test]
    fn escape_backs_out_of_the_difficulty_and_the_general_select() {
        let mut s = with_campaigns(setup());
        s.select_campaign(b"USA", "WinFactionUSMedium");
        assert_eq!(s.escape(), None);
        assert_eq!(s.screen, Screen::Main { single: true });
        assert!(s.campaign.is_empty());
        s.select_campaign(b"", "WinFactionTrainingMedium");
        s.campaign_difficulty(1);
        assert_eq!(s.escape(), None);
        assert_eq!(s.screen, Screen::Main { single: false });
    }

    #[test]
    fn the_money_format_takes_the_amount() {
        assert_eq!(money("$%d", 10000), "$10000");
        assert_eq!(money("MISSING", 5), "5");
    }

    #[test]
    fn a_map_folder_names_it_without_a_cached_name() {
        assert_eq!(
            folder_name("maps\\tournament desert\\tournament desert.map"),
            "tournament desert"
        );
    }
}
