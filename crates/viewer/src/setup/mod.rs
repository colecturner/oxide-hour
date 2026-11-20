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
//!
//! # Layout
//!
//! This file keeps [`Setup`]'s state, its construction and the shared
//! types. [`Setup`]'s methods are spread over the children by screen:
//! `main_menu` (the main menu's pages), `skirmish` (the skirmish setup and
//! game start), `map_select` (the map list and preview), `campaign`
//! (campaigns and the Generals' Challenge), `load_screens`, `transitions`
//! (`WindowTransitions.ini`), `input` (mouse and keys) and `draw`.
//! [`lan_shell`] adds the LAN screens; `skirmish_prefs` keeps the last
//! skirmish settings.

pub(crate) mod lan_shell;
mod skirmish_prefs;

use crate::campaign::Campaigns;
use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::hud::{HudFrame, HudTexture, ImageRef};
use crate::wnd::{Layout, MapPreview, SKINNY_BORDER};
use oxide_hour_data::game_text::GameText;
use oxide_hour_data::GameData;
use oxide_hour_formats::game_info::{
    GameInfo, GameSlot, SlotState, MAX_SLOTS, PLAYERTEMPLATE_MIN, PLAYERTEMPLATE_RANDOM,
};
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::{FileSystem, Source};
use oxide_hour_tools::headless::{CampaignGame, SkirmishGame};

mod campaign;
mod draw;
mod input;
mod load_screens;
mod main_menu;
mod map_select;
mod skirmish;
mod transitions;

use campaign::*;
use map_select::*;
use skirmish::*;
pub(crate) use transitions::transitions_from;
use transitions::*;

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
    pub lan: Option<Box<oxide_hour_net::lan::api::LanGameStart>>,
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
const NUM_GENERALS: usize = oxide_hour_data::challenge::NUM_GENERALS;

/// `TELETYPE_SKIP`: the bio's characters an update types.
const TELETYPE_SKIP: usize = 2;

/// The shell's updates a second, for the bio's typing.
const SHELL_UPDATES_PER_SECOND: f32 = 30.0;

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
        oxide_hour_data::credits::Credits,
        oxide_hour_data::language::GlobalLanguage,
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
            if let Ok(loaded) = oxide_hour_tools::headless::load_game_data(fs) {
                data = loaded;
            }
            let mut bytes = Vec::new();
            if matches!(fs.copy(b"Maps\\MapCache.ini", &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
            // `CreditsManager::load` and `GlobalLanguage::init`.
            let language = oxide_hour_data::language::language_file_name("English");
            for name in [&b"Data\\INI\\Credits.ini"[..], &language] {
                let mut bytes = Vec::new();
                if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                    let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
                }
            }
            // `MapCache::updateCache`: the user data's maps join the
            // game's (`loadUserMaps`); the shell reads them from there.
            if let Some(root) = oxide_hour_tools::lan_replay::user_data_dir() {
                // `MapFileHandling` marks the objects whose templates are
                // tech buildings or preview supply sources.
                let kinds = oxide_hour_data::map_cache::preview_kinds(&data.things);
                let _ = oxide_hour_data::map_cache::scan_user_maps_with(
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
                let dir = oxide_hour_formats::vfs::USER_MAP_DIR;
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
}

#[cfg(test)]
pub(crate) mod tests;
