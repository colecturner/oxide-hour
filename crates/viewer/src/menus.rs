// Based on EA's QuitMenu.cpp, OptionsMenu.cpp (saveOptions, setDefaults,
// OptionsMenuInit and the OptionPreferences getters), MessageBox.cpp,
// GameWindowManager::gogoMessageBox and UserPreferences.cpp, and the
// Menus/QuitMenu.wnd, OptionsMenu.wnd, MessageBox.wnd and QuitMessageBox.wnd
// layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The menus over a game and the shell: the quit menu Escape toggles in a
//! skirmish (`ToggleQuitMenu`), the options menu, and the yes/no message
//! boxes that confirm a quit or a restart.
//!
//! The options menu sets the music, sound effect and voice volumes and the
//! scroll speed; its other controls (display, network, mouse) are greyed.
//! Accept writes them as retail does to `Options.ini`, here under the user's
//! configuration directory (`$XDG_CONFIG_HOME/iron-dunes`, else
//! `~/.config/iron-dunes`; `OXIDE_HOUR_CONFIG_DIR` overrides it), never the
//! game's install. The quit menu's save and load opens
//! `PopupSaveLoad.wnd` ([`crate::save_menu`]) when the game can be saved;
//! surrender is the network games' and does not arise.

use crate::audio::Volumes;
use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::hud::{HudFrame, HudTexture};
use crate::wnd::Layout;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::FileSystem;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The menus' first image texture id, clear of the shell's and a game's.
const MENU_TEXTURES: u32 = 0x5000_0000;

/// The options' check boxes and the `UserPreferences` key each saves
/// (`saveOptions`: `yes` or `no`).
const OPTIONS_CHECKS: [(&str, &str); 3] = [
    ("CheckAlternateMouse", "UseAlternateMouse"),
    ("Retaliation", "Retaliation"),
    ("CheckDoubleClickAttackMove", "UseDoubleClickAttackMove"),
];

/// The windows retail 1.04 never shows in its options menu, though
/// `OptionsMenu.wnd` has them: the HTTP proxy entry and its label, and
/// the send delay check box.
const OPTIONS_NOT_SHOWN: [&str; 3] = [
    "TextEntryHTTPProxy",
    "StaticTextHTTPProxy",
    "CheckSendDelay",
];

/// The options menu's controls this port does not have, greyed.
const OPTIONS_UNAVAILABLE: [&str; 10] = [
    "SliderGamma",
    "ComboBoxAntiAliasing",
    "CheckLanguageFilter",
    "CheckSendDelay",
    "TextEntryHTTPProxy",
    "ButtonKeyboardOptions",
    "CheckBoxSaveCamera",
    "CheckBoxUseCamera",
    "CheckBoxDrawAnchor",
    "CheckBoxMoveAnchor",
];

/// `OptionsMenuInit` in a game (not the shell): the controls it disables
/// that the shell leaves on. The port keeps them on in the shell as retail
/// does, though each only shows what the port runs with (the window's
/// size, the drawn detail, the LAN's address) and the refresh probes no
/// firewall, so a pick changes nothing.
const OPTIONS_SHELL_ONLY: [&str; 5] = [
    "ComboBoxDetail",
    "ComboBoxResolution",
    "ComboBoxIP",
    "ComboBoxOnlineIP",
    "ButtonFirewallRefresh",
];

/// `OptionsMenu.wnd`'s detail combo box and the advanced display options
/// its Custom entry shows (`showAdvancedOptions`).
const DETAIL_COMBO: &str = "ComboBoxDetail";
const ADVANCED_WINDOW: &str = "WinAdvancedDisplayOptions";

/// The detail combo's entries (`HIGHDETAIL` to `CUSTOMDETAIL`) and the
/// `StaticGameLODNames` entry each stands for (`saveOptions`).
const DETAIL_LEVELS: [&str; 4] = ["High", "Medium", "Low", "Custom"];
const CUSTOM_DETAIL: usize = 3;
/// The level `GameLODManager::findStaticLODLevel` finds: this port draws
/// at High.
const IDEAL_DETAIL: usize = 0;

/// The advanced options' check boxes, the `Options.ini` key `saveOptions`
/// writes for each in the custom detail, and whether the key holds the
/// box's opposite (`DynamicLOD` for "no dynamic LOD").
const ADVANCED_CHECKS: [(&str, &str, bool); 10] = [
    ("Check3DShadows", "UseShadowVolumes", false),
    ("Check2DShadows", "UseShadowDecals", false),
    ("CheckCloudShadows", "UseCloudMap", false),
    ("CheckGroundLighting", "UseLightMap", false),
    ("CheckSmoothWater", "ShowSoftWaterEdge", false),
    ("CheckExtraAnimations", "ExtraAnimations", false),
    ("CheckNoDynamicLOD", "DynamicLOD", true),
    ("CheckHeatEffects", "HeatEffects", false),
    ("CheckBehindBuilding", "BuildingOcclusion", false),
    ("CheckShowProps", "ShowTrees", false),
];
/// "Unlock FPS": shown and toggled, never written (`saveOptions` leaves
/// `FPSLimit` out).
const UNLOCK_FPS: &str = "CheckUnlockFPS";
const TEXTURE_SLIDER: &str = "LowResSlider";
const PARTICLE_SLIDER: &str = "ParticleCapSlider";

/// The firewall port override's entry: `OptionsMenu.wnd` gives it
/// `NUMERICALONLY` and a `MAXLEN` of 16, the terminator's place among them.
const FIREWALL_ENTRY: &str = "TextEntryFirewallPortOverride";
const FIREWALL_ENTRY_CHARS: usize = 15;

/// `OptionPreferences::getFirewallPortOverride`: the preference, 0 when
/// out of range; `GlobalData`'s 0 without one.
fn firewall_port_pref(p: &Prefs) -> u16 {
    p.get("FirewallPortOverride")
        .map_or(0, |v| u16::try_from(atoi(v)).unwrap_or(0))
}

/// The options entry that picks between Stock and ShockWave.
const MOD_BUTTON: &str = "ButtonKeyboardOptions";

fn mod_label(choice: crate::mod_choice::Choice) -> String {
    format!("Mod: {}", choice.name())
}

/// `UserPreferences`: a file of `key = value` lines, kept in key order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prefs {
    pub entries: BTreeMap<String, String>,
}

impl Prefs {
    /// `UserPreferences::load`: each line trimmed and split at its first
    /// `=`, both sides trimmed; a line without a key or a value is skipped.
    pub fn parse(text: &str) -> Self {
        let mut entries = BTreeMap::new();
        for line in text.lines() {
            let Some((key, value)) = line.trim().split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            if key.is_empty() || value.is_empty() {
                continue;
            }
            entries.insert(key.to_owned(), value.to_owned());
        }
        Self { entries }
    }

    /// `UserPreferences::write`: `"%s = %s\n"` for each entry in order.
    pub fn to_text(&self) -> String {
        self.entries
            .iter()
            .map(|(k, v)| format!("{k} = {v}\n"))
            .collect()
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    fn set(&mut self, key: &str, value: impl ToString) {
        self.entries.insert(key.to_owned(), value.to_string());
    }
}

/// `Options.ini` under the user's configuration directory.
pub fn options_path() -> Option<PathBuf> {
    let dir = match oxide_hour_core::env::var_os("OXIDE_HOUR_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => match std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
            Some(dir) => PathBuf::from(dir).join("iron-dunes"),
            #[cfg(windows)]
            None => PathBuf::from(std::env::var_os("APPDATA")?).join("iron-dunes"),
            #[cfg(not(windows))]
            None => PathBuf::from(std::env::var_os("HOME")?)
                .join(".config")
                .join("iron-dunes"),
        },
    };
    Some(dir.join("Options.ini"))
}

/// C's `atoi`: leading blanks, a sign, then digits; 0 without any.
fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'-') => (-1i64, &s[1..]),
        Some(b'+') => (1, &s[1..]),
        _ => (1, s),
    };
    let mut value: i64 = 0;
    for b in digits.bytes().take_while(u8::is_ascii_digit) {
        value = (value * 10 + i64::from(b - b'0')).min(i64::from(i32::MAX) + 1);
    }
    (sign * value).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// C's `atof`: the longest leading number; 0 without one.
fn atof(s: &str) -> f32 {
    let s = s.trim_start();
    (1..=s.len())
        .rev()
        .filter(|&n| s.is_char_boundary(n))
        .find_map(|n| s[..n].parse::<f64>().ok())
        .map_or(0.0, |v| v as f32)
}

/// What the options fall back on: `AudioSettings.ini`'s default volumes
/// and `Relative2DVolume`, and `GameData.ini`'s
/// `KeyboardDefaultScrollSpeedFactor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Defaults {
    pub relative_2d: f32,
    pub sound: f32,
    pub sound_3d: f32,
    pub speech: f32,
    pub music: f32,
    pub scroll: f32,
}

impl Defaults {
    fn of(data: &GameData) -> Self {
        let s = &data.audio.settings;
        Self {
            relative_2d: s.relative_2d_volume,
            sound: s.default_sound_volume,
            sound_3d: s.default_3d_sound_volume,
            speech: s.default_speech_volume,
            music: s.default_music_volume,
            scroll: data.global_data.keyboard_default_scroll_factor,
        }
    }

    fn load(fs: &mut FileSystem) -> Self {
        let mut data = GameData::default();
        for file in [
            &b"Data\\INI\\AudioSettings.ini"[..],
            b"Data\\INI\\GameData.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(file, &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
        }
        Self::of(&data)
    }
}

/// `GameLODManager::init`: `GameLOD.ini`'s static levels.
fn load_lod(fs: &mut FileSystem) -> Vec<oxide_hour_data::game_lod::StaticGameLodInfo> {
    let mut data = GameData::default();
    let mut bytes = Vec::new();
    if matches!(fs.copy(b"Data\\INI\\GameLOD.ini", &mut bytes), Ok(Some(_))) {
        let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
    }
    data.game_lod.static_info.to_vec()
}

/// The detail entry (`HIGHDETAIL` .. `CUSTOMDETAIL`) of a
/// `StaticGameLOD` preference; the ideal level without one.
fn detail_entry(p: &Prefs) -> usize {
    p.get("StaticGameLOD")
        .and_then(|v| DETAIL_LEVELS.iter().position(|l| l.eq_ignore_ascii_case(v)))
        .unwrap_or(IDEAL_DETAIL)
}

/// The static level (`StaticGameLODNames` index) of a detail entry.
fn static_level(entry: usize) -> usize {
    match entry {
        0 => 2,
        1 => 1,
        2 => 0,
        _ => 3,
    }
}

/// `OptionPreferences::getMusicVolume`, 0 to 100.
fn music_pref(p: &Prefs, d: &Defaults) -> f32 {
    match p.get("MusicVolume") {
        Some(v) => atof(v).max(0.0),
        None => d.music * 100.0,
    }
}

/// `getSoundVolume`: the 2D volume, lowered by a negative relative volume.
fn sound_pref(p: &Prefs, d: &Defaults) -> f32 {
    match p.get("SFXVolume") {
        Some(v) => atof(v).max(0.0),
        None if d.relative_2d < 0.0 => d.sound * 100.0 * (1.0 + d.relative_2d),
        None => d.sound * 100.0,
    }
}

/// `get3DSoundVolume`: the 3D volume, lowered by a positive relative one.
fn sound_3d_pref(p: &Prefs, d: &Defaults) -> f32 {
    match p.get("SFX3DVolume") {
        Some(v) => atof(v).max(0.0),
        None if d.relative_2d > 0.0 => d.sound_3d * 100.0 * (1.0 - d.relative_2d),
        None => d.sound_3d * 100.0,
    }
}

/// `getSpeechVolume`.
fn speech_pref(p: &Prefs, d: &Defaults) -> f32 {
    match p.get("VoiceVolume") {
        Some(v) => atof(v).max(0.0),
        None => d.speech * 100.0,
    }
}

/// `getScrollFactor`: 0 to 100 saved, a factor of 0 to 1.
fn scroll_pref(p: &Prefs, d: &Defaults) -> f32 {
    match p.get("ScrollFactor") {
        Some(v) => atoi(v).clamp(0, 100) as f32 / 100.0,
        None => d.scroll,
    }
}

/// The settings the options decide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// `GlobalData::m_keyboardScrollFactor`.
    pub scroll_factor: f32,
    pub volumes: Volumes,
}

impl Settings {
    /// At start-up: `GlobalData`'s `m_keyboardScrollFactor =
    /// getScrollFactor()` and `AudioManager::init`'s system volumes from
    /// the preferred ones (`OptionPreferences` / 100).
    pub fn from_prefs(p: &Prefs, d: &Defaults) -> Self {
        Self {
            scroll_factor: scroll_pref(p, d),
            volumes: Volumes {
                music: music_pref(p, d) / 100.0,
                sound: sound_pref(p, d) / 100.0,
                sound_3d: sound_3d_pref(p, d) / 100.0,
                speech: speech_pref(p, d) / 100.0,
            },
        }
    }
}

/// `saveOptions` for the sliders this port has: the settings and the
/// preferences they write.
fn save_sliders(
    prefs: &mut Prefs,
    settings: &mut Settings,
    relative_2d: f32,
    [scroll, music, sfx, voice]: [i32; 4],
) {
    settings.scroll_factor = scroll as f32 / 100.0;
    prefs.set("ScrollFactor", scroll);
    prefs.set("MusicVolume", music);
    settings.volumes.music = music as f32 / 100.0;
    // Both sound effect volumes share the slider; the relative volume
    // lowers one of them.
    let (mut sound_2d, mut sound_3d) = (sfx as f32 / 100.0, sfx as f32 / 100.0);
    let relative = relative_2d.clamp(-1.0, 1.0);
    if relative < 0.0 {
        sound_2d *= 1.0 + relative;
    } else {
        sound_3d *= 1.0 - relative;
    }
    settings.volumes.sound = sound_2d;
    settings.volumes.sound_3d = sound_3d;
    prefs.set("SFXVolume", (sound_2d * 100.0) as i32);
    prefs.set("SFX3DVolume", (sound_3d * 100.0) as i32);
    prefs.set("VoiceVolume", voice);
    settings.volumes.speech = voice as f32 / 100.0;
}

/// What a confirmation's yes does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    /// The quit menu's exit (`exitQuitMenu`).
    ExitGame,
    /// The quit menu's restart (`restartMissionMenu`).
    Restart,
    /// The main menu's exit (`quitCallback`).
    QuitProgram,
    /// The replay list's delete or copy (`ReplayMenu.cpp`'s
    /// `MessageBoxYesNo(..., reallyDeleteReplay / reallyCopyReplay,
    /// NULL)`).
    Replay,
}

/// A message box up: its layout, filled, and its yes.
struct Popup {
    layout: Layout,
    confirm: Confirm,
}

/// What the window does after a click or key.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The quit menu came up: `setGamePaused(TRUE)`.
    Pause,
    /// It went: `setGamePaused(FALSE)`.
    Resume,
    /// Out to the score screen.
    ExitGame,
    /// The same game again.
    Restart,
    /// Out of the program.
    QuitProgram,
    /// The options were accepted.
    Applied(Settings),
    /// The options were accepted with another mod picked: save it and
    /// restart with it.
    SwitchMod(crate::mod_choice::Choice),
    /// `GameState::saveGame` into the file with the description.
    Save { file: PathBuf, description: String },
    /// `GameState::loadGame` of the file.
    Load(PathBuf),
    /// The replay list's question answered: yes, or no.
    ReplayAnswer(bool),
}

pub struct Menus {
    images: Option<ImageLoader>,
    text: Option<Text>,
    /// The quit menu `ToggleQuitMenu` shows: `QuitMenu.wnd`, or in a
    /// multiplayer game or a replay `QuitNoSave.wnd`; the other waits in
    /// `other_quit_menu`.
    quit_menu: Option<Layout>,
    other_quit_menu: Option<Layout>,
    no_save: bool,
    options: Option<Layout>,
    message_box: Option<Layout>,
    quit_message_box: Option<Layout>,
    /// `PopupSaveLoad.wnd`, and the menu made of it while up.
    save_load: Option<Layout>,
    save_menu: Option<crate::save_menu::SaveLoadMenu>,
    /// While a game that can be saved runs: `setEditDescription`'s
    /// default description.
    pub save_description: Option<String>,
    quit_open: bool,
    options_open: bool,
    popup: Option<Popup>,
    /// The slider the mouse holds.
    dragging: Option<usize>,
    /// The mod picked on the options screen, applied when it is accepted;
    /// `None` where no choice is offered (in a game, or without ShockWave).
    pending_mod: Option<(crate::mod_choice::Choice, crate::mod_choice::Choice)>,
    prefs: Prefs,
    path: Option<PathBuf>,
    defaults: Defaults,
    /// `GlobalData::m_firewallPortOverride`, and its entry's text while
    /// the entry has the focus (a click on it).
    firewall_port_override: u16,
    firewall_entry: Option<String>,
    /// The settings in force.
    pub settings: Settings,
    /// `GameLOD.ini`'s static levels (`StaticGameLODNames` order).
    lod: Vec<oxide_hour_data::game_lod::StaticGameLodInfo>,
    /// The detail entry the options opened with (`getStaticLODLevel`), and
    /// whether they opened in a game.
    detail_at_open: usize,
    options_in_game: bool,
    /// The screen the menus were last drawn on: the display mode the game
    /// runs in, which the options' resolution box shows.
    screen: std::cell::Cell<[f32; 2]>,
}

impl Menus {
    /// The layouts from the install and the saved options.
    pub fn new(fs: Option<&mut FileSystem>) -> Self {
        let path = options_path();
        let prefs = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .map(|bytes| Prefs::parse(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default();
        let (images, text, layouts, defaults, lod) = match fs {
            Some(fs) => {
                let mut images = ImageLoader::new(fs).numbered_from(MENU_TEXTURES);
                let text = Text::load(fs);
                let mut load = |name: &[u8]| Layout::load(fs, &mut images, &text, name);
                let layouts = [
                    load(b"Window\\Menus\\QuitMenu.wnd"),
                    load(b"Window\\Menus\\OptionsMenu.wnd"),
                    load(b"Window\\Menus\\MessageBox.wnd"),
                    load(b"Window\\Menus\\QuitMessageBox.wnd"),
                    load(b"Window\\Menus\\PopupSaveLoad.wnd"),
                    load(b"Window\\Menus\\QuitNoSave.wnd"),
                ];
                let defaults = Defaults::load(fs);
                (Some(images), Some(text), layouts, defaults, load_lod(fs))
            }
            None => (
                None,
                None,
                [None, None, None, None, None, None],
                Defaults::of(&GameData::default()),
                GameData::default().game_lod.static_info.to_vec(),
            ),
        };
        let [quit_menu, options, message_box, quit_message_box, save_load, no_save_quit] = layouts;
        let settings = Settings::from_prefs(&prefs, &defaults);
        let mut menus = Self {
            images,
            text,
            quit_menu,
            other_quit_menu: no_save_quit,
            no_save: false,
            options,
            message_box,
            quit_message_box,
            save_load,
            save_menu: None,
            save_description: None,
            quit_open: false,
            options_open: false,
            popup: None,
            dragging: None,
            pending_mod: None,
            firewall_port_override: firewall_port_pref(&prefs),
            firewall_entry: None,
            prefs,
            path,
            defaults,
            settings,
            lod,
            detail_at_open: IDEAL_DETAIL,
            options_in_game: false,
            screen: std::cell::Cell::new([0.0, 0.0]),
        };
        menus.init_quit_menu();
        menus
    }

    /// The keyboard and edge scroll's speed against the default:
    /// `LookAtTranslator` scrolls `SCROLL_AMT * m_keyboardScrollFactor`,
    /// and this client's own rate stands for the default factor's.
    pub fn scroll_scale(&self) -> f32 {
        if self.defaults.scroll > 0.0 {
            self.settings.scroll_factor / self.defaults.scroll
        } else {
            1.0
        }
    }

    pub fn take_hud_textures(&mut self) -> Vec<(u32, HudTexture)> {
        self.images
            .as_mut()
            .map(|i| std::mem::take(&mut i.new_textures))
            .unwrap_or_default()
    }

    fn fetch(&self, label: &str) -> String {
        self.text
            .as_ref()
            .map_or_else(|| label.to_owned(), |t| t.fetch_shown(label.as_bytes()))
    }

    /// Something is up and takes the input.
    pub fn is_open(&self) -> bool {
        self.quit_open || self.options_open || self.popup.is_some() || self.save_menu.is_some()
    }

    /// Everything goes (a game's end, the shell's return).
    pub fn close(&mut self) {
        self.quit_open = false;
        self.options_open = false;
        self.popup = None;
        self.save_menu = None;
        self.dragging = None;
    }

    /// `QuitMenu.wnd` as `ToggleQuitMenu` shows it in a skirmish or a
    /// single player game: the restart keeps its text, the options are on,
    /// and save and load is on while the game can be saved.
    fn init_quit_menu(&mut self) {
        let saveable = self.save_description.is_some() && self.save_load.is_some();
        let Some(q) = &mut self.quit_menu else { return };
        if let Some(s) = q.state_of("ButtonSaveLoad") {
            s.disabled = !saveable;
        }
    }

    /// The quit menu's `ButtonSaveLoad`: `SaveLoadMenuInit`.
    fn open_save_load(&mut self) {
        let (Some(layout), Some(description)) = (&self.save_load, &self.save_description) else {
            return;
        };
        let Some(dir) = crate::save_menu::save_directory() else {
            return;
        };
        let text = self.text.clone();
        let label = move |l: &[u8]| match &text {
            Some(t) => t.fetch_shown(l),
            None => String::from_utf8_lossy(l).into_owned(),
        };
        self.save_menu = Some(crate::save_menu::SaveLoadMenu::open(
            layout.clone(),
            dir,
            description.clone(),
            self.fetch("GUI:NewSaveGame"),
            label,
        ));
    }

    /// The save menu's request: a save or a load closes it
    /// (`closeSaveMenu`), back to the quit menu.
    fn save_request(&mut self, request: Option<crate::save_menu::Request>) -> Option<Event> {
        use crate::save_menu::Request;
        match request? {
            Request::Close => {
                self.save_menu = None;
                None
            }
            Request::Save { file, description } => {
                self.save_menu = None;
                Some(Event::Save { file, description })
            }
            Request::Load(file) => {
                self.save_menu = None;
                self.close();
                Some(Event::Load(file))
            }
        }
    }

    /// Typed text, for the save menu's description or the options' port
    /// entry (digits only, `NUMERICALONLY`).
    pub fn type_text(&mut self, text: &str) {
        if let Some(m) = &mut self.save_menu {
            m.type_text(text);
            return;
        }
        if !self.options_open || self.popup.is_some() {
            return;
        }
        let Some(entry) = &mut self.firewall_entry else {
            return;
        };
        for c in text.chars() {
            match c {
                '\u{8}' => {
                    entry.pop();
                }
                c if c.is_ascii_digit() && entry.chars().count() < FIREWALL_ENTRY_CHARS => {
                    entry.push(c);
                }
                _ => {}
            }
        }
        self.set_firewall_text();
    }

    /// Enter: the save menu's description confirmed.
    pub fn enter(&mut self) -> Option<Event> {
        let request = self.save_menu.as_mut()?.key_enter();
        self.save_request(request)
    }

    /// `ToggleQuitMenu`'s layout: `QuitNoSave.wnd` in a multiplayer game
    /// or a replay (`isInMultiplayerGame() || isInReplayGame()`), else
    /// `QuitMenu.wnd`. It changes only while the menu is down.
    pub fn set_no_save(&mut self, no_save: bool) {
        if no_save != self.no_save && !self.quit_open {
            self.no_save = no_save;
            std::mem::swap(&mut self.quit_menu, &mut self.other_quit_menu);
            self.init_quit_menu();
        }
    }

    /// `ToggleQuitMenu`: with the options up their back button is pressed;
    /// else the menu goes (taking a confirmation with it) or comes.
    pub fn toggle_quit_menu(&mut self) -> Option<Event> {
        if self.options_open {
            self.close_options();
            return None;
        }
        if self.quit_open {
            self.quit_open = false;
            self.popup = None;
            return Some(Event::Resume);
        }
        self.quit_menu.as_ref()?;
        self.popup = None;
        self.quit_open = true;
        self.init_quit_menu();
        Some(Event::Pause)
    }

    /// `HideQuitMenu`: the quit menu and its confirmation go if it is up
    /// (the options, which `ToggleQuitMenu` backs out of, stay).
    pub fn hide_quit_menu(&mut self) -> Option<Event> {
        if !self.quit_open {
            return None;
        }
        self.quit_open = false;
        self.popup = None;
        Some(Event::Resume)
    }

    /// `gogoMessageBox` with yes and no: the yes button where the layout
    /// has the OK one and the no where it has the cancel one, the title and
    /// the message filled.
    fn message_box(&mut self, quit_box: bool, title: &str, body: &str, confirm: Confirm) {
        let (title, body) = (self.fetch(title), self.fetch(body));
        let template = if quit_box {
            &self.quit_message_box
        } else {
            &self.message_box
        };
        let Some(mut layout) = template.clone() else {
            return;
        };
        let top_left = |l: &Layout, name: &str| {
            l.find(name).map(|i| {
                let r = l.windows[i].rect;
                [r[0], r[1]]
            })
        };
        let ok = top_left(&layout, "ButtonOk");
        let cancel = top_left(&layout, "ButtonCancel");
        for (name, at) in [("ButtonYes", ok), ("ButtonNo", cancel)] {
            if let Some(s) = layout.state_of(name) {
                s.position = at;
                s.hidden = Some(false);
            }
        }
        if let Some(s) = layout.state_of("StaticTextTitle") {
            s.text = Some(title);
        }
        if let Some(s) = layout.state_of("StaticTextMessage") {
            s.text = Some(body);
        }
        self.popup = Some(Popup { layout, confirm });
    }

    /// The main menu's exit: `QuitMessageBoxYesNo(GUI:QuitPopupTitle,
    /// GUI:QuitPopupMessage, quitCallback)`; false without the layout.
    pub fn confirm_quit(&mut self) -> bool {
        self.message_box(
            true,
            "GUI:QuitPopupTitle",
            "GUI:QuitPopupMessage",
            Confirm::QuitProgram,
        );
        self.popup.is_some()
    }

    /// The replay list's delete (`GUI:DeleteFile`, `GUI:AreYouSureDelete`)
    /// or copy (`GUI:CopyReplay`, `GUI:AreYouSureCopy`) in `MessageBox.wnd`
    /// (`MessageBoxYesNo`); false without the layout.
    pub fn confirm_replay(&mut self, delete: bool) -> bool {
        let (title, body) = if delete {
            ("GUI:DeleteFile", "GUI:AreYouSureDelete")
        } else {
            ("GUI:CopyReplay", "GUI:AreYouSureCopy")
        };
        self.message_box(false, title, body, Confirm::Replay);
        self.popup.is_some()
    }

    /// `OptionsMenuInit`: the sliders from the settings and preferences,
    /// the check boxes from the preferences, the controls this port lacks
    /// greyed.
    pub fn open_options(&mut self) {
        self.open_options_for(crate::mod_choice::offered(), false);
    }

    /// [`Self::open_options`] with the mod choice on offer (the shell's
    /// options, where ShockWave is at hand) or without it, in a game or
    /// the shell.
    fn open_options_for(&mut self, mod_now: Option<crate::mod_choice::Choice>, in_game: bool) {
        self.pending_mod = mod_now.map(|now| (now, now));
        let (p, d) = (&self.prefs, &self.defaults);
        let scroll = (self.settings.scroll_factor * 100.0) as i32;
        let music = music_pref(p, d) as i32;
        let sfx = sound_pref(p, d).max(sound_3d_pref(p, d)) as i32;
        let voice = speech_pref(p, d) as i32;
        let gamma = p.get("Gamma").map_or(50, atoi);
        let yes = |key: &str, default: bool| {
            p.get(key)
                .map_or(default, |v| v.eq_ignore_ascii_case("yes"))
        };
        // `OptionsMenuInit`: the display modes (here the one the game runs
        // in, `%d x %d`) and the detail presets, each showing the setting
        // in force (the static LOD; the port draws High).
        let [sw, sh] = self.screen.get();
        let resolution = if sw > 0.0 {
            format!("{} x {}", sw as i32, sh as i32)
        } else {
            "800 x 600".to_owned()
        };
        let details: Vec<String> = ["GUI:High", "GUI:Medium", "GUI:Low", "GUI:Custom"]
            .iter()
            .map(|l| self.fetch(l))
            .collect();
        let detail = detail_entry(p);
        let checks = [
            ("CheckAlternateMouse", yes("UseAlternateMouse", false)),
            ("Retaliation", yes("Retaliation", true)),
            (
                "CheckDoubleClickAttackMove",
                yes("UseDoubleClickAttackMove", false),
            ),
        ];
        let Some(o) = &mut self.options else { return };
        let white = [255, 255, 255, 255];
        if let Some(s) = o.state_of("ComboBoxResolution") {
            s.items = vec![(resolution, white)];
            s.selected = Some(0);
        }
        if let Some(s) = o.state_of("ComboBoxDetail") {
            s.items = details.into_iter().map(|t| (t, white)).collect();
            s.selected = Some(detail);
        }
        for name in OPTIONS_UNAVAILABLE {
            if let Some(s) = o.state_of(name) {
                s.disabled = true;
            }
        }
        for name in OPTIONS_SHELL_ONLY {
            if let Some(s) = o.state_of(name) {
                s.disabled = in_game;
            }
        }
        for name in OPTIONS_NOT_SHOWN {
            if let Some(s) = o.state_of(name) {
                s.hidden = Some(true);
            }
        }
        // `OptionsMenuInit`: each IP box lists the machine's addresses
        // (`IPEnumeration`), the preferred one selected, else the first.
        let ip = crate::setup::lan_shell::local_ip().to_string();
        for name in ["ComboBoxIP", "ComboBoxOnlineIP"] {
            if let Some(s) = o.state_of(name) {
                s.items = vec![(ip.clone(), white)];
                s.selected = Some(0);
            }
        }
        for (name, checked) in checks {
            if let Some(s) = o.state_of(name) {
                s.checked = checked;
            }
        }
        for (name, value) in [
            ("SliderScrollSpeed", scroll),
            ("SliderMusicVolume", music),
            ("SliderSFXVolume", sfx),
            ("SliderVoiceVolume", voice),
            ("SliderGamma", gamma),
        ] {
            if let Some(s) = o.state_of(name) {
                s.value = value;
            }
        }
        // The proxy entry holds no text; the port entry the override, empty
        // when 0 (`GadgetTextEntrySetText`).
        if let Some(s) = o.state_of("TextEntryHTTPProxy") {
            s.text = Some(String::new());
        }
        let port = self.firewall_port_override;
        if let Some(s) = o.state_of(FIREWALL_ENTRY) {
            s.text = Some(if port == 0 {
                String::new()
            } else {
                port.to_string()
            });
        }
        // Where ShockWave is at hand the keyboard options button (which
        // this port greys) is the mod button, showing the mod picked.
        if let Some(mod_now) = mod_now {
            // The layout parks the button off screen: it comes to the free
            // spot beside the "retaliation" box.
            let spot = o.find("Retaliation").map(|i| o.windows[i].rect);
            let wide = o.find("CheckDoubleClickAttackMove");
            let wide = wide.map(|i| o.windows[i].rect);
            if let Some(s) = o.state_of(MOD_BUTTON) {
                s.disabled = false;
                s.hidden = Some(false);
                s.text = Some(mod_label(mod_now));
                if let (Some(row), Some(col)) = (spot, wide) {
                    s.position = Some([col[0], row[1]]);
                    s.size = Some([col[2] - col[0], row[3] - row[1]]);
                }
            }
        }
        if let Some(s) = o.state_of("LabelVersion") {
            s.text = Some(format!("Iron Dunes {}", env!("CARGO_PKG_VERSION")));
        }
        o.open = None;
        self.detail_at_open = detail;
        self.options_in_game = in_game;
        self.init_advanced(detail);
        self.options_open = true;
    }

    /// `OptionsMenuInit`'s advanced display options, from `GlobalData` as
    /// `applyStaticLODLevel` left it: the level's `GameLOD.ini` preset, or
    /// for the custom level the `OptionPreferences` getters (each falling
    /// back on the High preset, the `GlobalData` this port starts with).
    /// The panel is hidden (`winHide(TRUE)`).
    fn init_advanced(&mut self, detail: usize) {
        let level = static_level(detail);
        let high = self.lod.get(2).cloned().unwrap_or_default();
        let custom = level == 3;
        let preset = if custom {
            high.clone()
        } else {
            self.lod.get(level).cloned().unwrap_or_default()
        };
        let p = &self.prefs;
        let pref = |key: &str, preset: bool| -> bool {
            if !custom {
                return preset;
            }
            p.get(key).map_or(preset, |v| v.eq_ignore_ascii_case("yes"))
        };
        // `getRecommendedTextureReduction` for a preset level; the
        // custom level's `TextureReduction` (unknown: none).
        let reduction = if custom {
            p.get("TextureReduction").map_or(0, atoi).clamp(0, 2)
        } else {
            self.lod
                .get(static_level(IDEAL_DETAIL))
                .map_or(0, |l| l.texture_reduction)
        };
        let particles = if custom {
            p.get("MaxParticleCount")
                .map_or(high.max_particle_count, atoi)
        } else {
            preset.max_particle_count
        };
        // `m_enableBehindBuildingMarkers` is not a level's: the preference,
        // else `GlobalData`'s true.
        let occlusion = p
            .get("BuildingOcclusion")
            .is_none_or(|v| v.eq_ignore_ascii_case("yes"));
        let checks = [
            pref("UseShadowVolumes", preset.use_shadow_volumes),
            pref("UseShadowDecals", preset.use_shadow_decals),
            pref("UseCloudMap", preset.use_cloud_map),
            pref("UseLightMap", preset.use_light_map),
            pref("ShowSoftWaterEdge", preset.show_soft_water_edge),
            pref("ExtraAnimations", preset.use_buildup_scaffolds),
            !pref("DynamicLOD", preset.enable_dynamic_lod),
            pref("HeatEffects", preset.use_heat_effects),
            occlusion,
            // `requestedTrees`: `m_memPassed` for a preset level.
            pref("ShowTrees", true),
        ];
        let unlock = !preset.use_fps_limit;
        let Some(o) = &mut self.options else { return };
        for ((name, _, _), checked) in ADVANCED_CHECKS.iter().zip(checks) {
            if let Some(s) = o.state_of(name) {
                s.checked = checked;
            }
        }
        if let Some(s) = o.state_of(UNLOCK_FPS) {
            s.checked = unlock;
        }
        if let Some(s) = o.state_of(TEXTURE_SLIDER) {
            s.value = 2 - reduction;
        }
        if let Some(s) = o.state_of(PARTICLE_SLIDER) {
            s.value = particles;
        }
        o.hide(ADVANCED_WINDOW, true);
    }

    /// The detail combo's entry picked.
    fn detail(&self) -> usize {
        self.options
            .as_ref()
            .and_then(|o| o.find(DETAIL_COMBO).and_then(|i| o.state[i].selected))
            .unwrap_or(self.detail_at_open)
    }

    /// A combo box entry chosen (`GCM_SELECTED`): the detail combo's
    /// Custom shows the advanced options.
    fn combo_selected(&mut self, name: &str) {
        if name == DETAIL_COMBO && self.detail() == CUSTOM_DETAIL {
            if let Some(o) = &mut self.options {
                o.hide(ADVANCED_WINDOW, false);
            }
        }
    }

    /// `DestroyOptionsLayout`.
    fn close_options(&mut self) {
        self.options_open = false;
        self.dragging = None;
        self.firewall_entry = None;
    }

    /// The port entry's text, shown with the caret while it has the focus.
    fn set_firewall_text(&mut self) {
        let shown = self.firewall_entry.as_ref().map(|t| format!("{t}_"));
        if let (Some(o), Some(shown)) = (self.options.as_mut(), shown) {
            if let Some(s) = o.state_of(FIREWALL_ENTRY) {
                s.text = Some(shown);
            }
        }
    }

    /// The port entry's text as typed (without the caret).
    fn firewall_text(&self) -> Option<String> {
        if let Some(t) = &self.firewall_entry {
            return Some(t.clone());
        }
        let o = self.options.as_ref()?;
        let i = o.find(FIREWALL_ENTRY)?;
        o.state[i].text.clone()
    }

    fn slider(&self, name: &str) -> i32 {
        self.options
            .as_ref()
            .and_then(|o| o.find(name).map(|i| o.state[i].value))
            .unwrap_or(0)
    }

    /// `setDefaults` for the sliders, and in the shell the detail
    /// (`findStaticLODLevel`).
    fn set_defaults(&mut self) {
        let d = self.defaults;
        let in_game = self.options_in_game;
        let Some(o) = &mut self.options else { return };
        if !in_game {
            if let Some(s) = o.state_of(DETAIL_COMBO) {
                s.selected = Some(IDEAL_DETAIL);
            }
        }
        for (name, value) in [
            ("SliderScrollSpeed", (d.scroll * 100.0) as i32),
            ("SliderMusicVolume", (d.music * 100.0) as i32),
            ("SliderSFXVolume", (d.sound.max(d.sound_3d) * 100.0) as i32),
            ("SliderVoiceVolume", (d.speech * 100.0) as i32),
        ] {
            if let Some(s) = o.state_of(name) {
                s.value = value;
            }
        }
    }

    /// The accept button: `saveOptions` then `pref->write`.
    fn accept(&mut self) -> Settings {
        let sliders = [
            "SliderScrollSpeed",
            "SliderMusicVolume",
            "SliderSFXVolume",
            "SliderVoiceVolume",
        ]
        .map(|n| self.slider(n));
        for (name, key) in OPTIONS_CHECKS {
            let checked = self
                .options
                .as_ref()
                .and_then(|o| o.find(name).map(|i| o.state[i].checked));
            if let Some(checked) = checked {
                self.prefs.set(key, if checked { "yes" } else { "no" });
            }
        }
        save_sliders(
            &mut self.prefs,
            &mut self.settings,
            self.defaults.relative_2d,
            sliders,
        );
        // `saveOptions`' firewall port override: `atoi` of the entry, 0
        // out of range, written when it changed.
        if let Some(text) = self.firewall_text() {
            let port = u16::try_from(atoi(&text)).unwrap_or(0);
            if port != self.firewall_port_override {
                self.firewall_port_override = port;
                self.prefs.set("FirewallPortOverride", port);
            }
        }
        self.firewall_entry = None;
        self.save_detail();
        if let Some(path) = &self.path {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, self.prefs.to_text()));
            match written {
                Ok(()) => eprintln!("options: saved {}", path.display()),
                Err(e) => eprintln!("options: {}: {e}", path.display()),
            }
        }
        self.settings
    }

    /// `saveOptions`' custom detail settings and its LOD: the advanced
    /// options are written only for the custom level, and `StaticGameLOD`
    /// only when the level changed (`setStaticLODLevel`). This port draws
    /// at its own detail whatever is picked.
    fn save_detail(&mut self) {
        let detail = self.detail();
        let Some(o) = &self.options else { return };
        let checked = |name: &str| o.find(name).is_some_and(|i| o.state[i].checked);
        let value = |name: &str| o.find(name).map(|i| o.state[i].value);
        let mut writes: Vec<(&str, String)> = Vec::new();
        if detail == CUSTOM_DETAIL {
            if let Some(v) = value(TEXTURE_SLIDER) {
                writes.push(("TextureReduction", (2 - v).to_string()));
            }
            for (name, key, inverted) in ADVANCED_CHECKS {
                let on = checked(name) != inverted;
                writes.push((key, if on { "yes" } else { "no" }.to_owned()));
            }
            if let Some(v) = value(PARTICLE_SLIDER) {
                writes.push(("MaxParticleCount", v.to_string()));
            }
        }
        if detail != self.detail_at_open && detail < DETAIL_LEVELS.len() {
            writes.push(("StaticGameLOD", DETAIL_LEVELS[detail].to_owned()));
        }
        for (key, v) in writes {
            self.prefs.set(key, v);
        }
        self.detail_at_open = detail;
    }

    /// Whether a left click at `p` goes down on a push button of the
    /// topmost layout, which clicks (`GadgetPushButton`'s `GWM_LEFT_DOWN`
    /// plays `GUIClick`).
    pub fn clicks(&self, p: [f32; 2], w: f32, h: f32) -> bool {
        let top = self.top();
        top.and_then(|l| l.hit(p, w, h))
            .is_some_and(|(i, _)| top.is_some_and(|l| l.windows[i].kind == "PUSHBUTTON"))
    }

    /// The topmost layout, the one that takes the mouse.
    fn top(&self) -> Option<&Layout> {
        if let Some(popup) = &self.popup {
            Some(&popup.layout)
        } else if let Some(m) = &self.save_menu {
            Some(&m.layout)
        } else if self.options_open {
            self.options.as_ref()
        } else if self.quit_open {
            self.quit_menu.as_ref()
        } else {
            None
        }
    }

    fn top_mut(&mut self) -> Option<&mut Layout> {
        if let Some(popup) = &mut self.popup {
            Some(&mut popup.layout)
        } else if let Some(m) = &mut self.save_menu {
            Some(&mut m.layout)
        } else if self.options_open {
            self.options.as_mut()
        } else if self.quit_open {
            self.quit_menu.as_mut()
        } else {
            None
        }
    }

    /// The left button goes down at `p`: a push button that clicks as it
    /// comes up (`GadgetPushButtonInput`) only goes down; anything else
    /// takes the click now.
    pub fn mouse_down(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Event> {
        let held = self.top().is_some_and(|l| {
            l.hit(p, w, h)
                .is_some_and(|(i, row)| row.is_none() && l.clicks_on_release(i))
        });
        if !held {
            return self.click(p, w, h);
        }
        if let Some(options) = self.options.as_mut().filter(|_| self.options_open) {
            options.open = None;
        }
        self.top_mut()?.push_down(p, w, h);
        None
    }

    /// The left button comes up at `p`: a slider is let go, and the held
    /// push button clicks when the mouse is still on it.
    pub fn mouse_up(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Event> {
        self.dragging = None;
        self.top_mut()?.push_up(p, w, h)?;
        self.click(p, w, h)
    }

    /// A left click: the topmost layout's `GBM_SELECTED` (or a slider's
    /// track).
    pub fn click(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Event> {
        if self.popup.is_none() {
            if let Some(m) = &mut self.save_menu {
                let (i, row) = m.layout.hit(p, w, h)?;
                let name = m.layout.windows[i].name.clone();
                let request = m.click(&name, row);
                return self.save_request(request);
            }
        }
        let top = if let Some(popup) = &self.popup {
            &popup.layout
        } else if self.options_open {
            let o = self.options.as_mut()?;
            let hit = o.hit(p, w, h);
            let open = o.open.take();
            let (i, row) = hit?;
            // A combo box opens and closes its list; a row of it chooses
            // (`GadgetComboBoxInput`, `GCM_SELECTED`).
            if o.windows[i].kind == "COMBOBOX" {
                match (open, row) {
                    (Some(was), Some(item)) if was == i => {
                        o.state[i].selected = Some(item);
                        let name = o.windows[i].name.clone();
                        self.combo_selected(&name);
                    }
                    (Some(was), _) if was == i => {}
                    _ => {
                        let selected = o.state[i].selected.unwrap_or(0);
                        let shown = o.windows[i].max_display;
                        o.state[i].scroll = selected.saturating_sub(shown.saturating_sub(1));
                        o.open = Some(i);
                    }
                }
                return None;
            }
            if o.windows[i].kind == "HORZSLIDER" {
                o.state[i].value = o.slider_value_at(i, p[0], w, h);
                self.dragging = Some(i);
                return None;
            }
            self.options.as_ref()?
        } else if self.quit_open {
            self.quit_menu.as_ref()?
        } else {
            return None;
        };
        let (i, _) = top.hit(p, w, h)?;
        let name = top.windows[i].name.clone();
        self.press(&name)
    }

    /// The topmost layout's button `name` is pressed (`GBM_SELECTED`).
    pub fn press(&mut self, name: &str) -> Option<Event> {
        if let Some(popup) = &self.popup {
            let confirm = popup.confirm;
            return match name {
                "ButtonYes" => {
                    self.popup = None;
                    self.confirmed(confirm)
                }
                "ButtonNo" => {
                    self.popup = None;
                    (confirm == Confirm::Replay).then_some(Event::ReplayAnswer(false))
                }
                _ => None,
            };
        }
        if self.options_open {
            return self.options_press(name);
        }
        if self.quit_open {
            return match name {
                "ButtonExit" => {
                    self.message_box(
                        true,
                        "GUI:QuitPopupTitle",
                        "GUI:QuitPopupMessage",
                        Confirm::ExitGame,
                    );
                    None
                }
                "ButtonReturn" => self.toggle_quit_menu(),
                "ButtonOptions" => {
                    // A game runs: no restart for a mod.
                    self.open_options_for(None, true);
                    None
                }
                "ButtonSaveLoad" => {
                    self.open_save_load();
                    None
                }
                "ButtonRestart" => {
                    self.message_box(
                        false,
                        "GUI:RestartConfirmationTitle",
                        "GUI:RestartConfirmation",
                        Confirm::Restart,
                    );
                    None
                }
                _ => None,
            };
        }
        None
    }

    /// A yes: `exitQuitMenu` and `restartMissionMenu` destroy the quit
    /// menu first.
    fn confirmed(&mut self, confirm: Confirm) -> Option<Event> {
        match confirm {
            Confirm::ExitGame => {
                self.close();
                Some(Event::ExitGame)
            }
            Confirm::Restart => {
                self.close();
                Some(Event::Restart)
            }
            Confirm::QuitProgram => Some(Event::QuitProgram),
            Confirm::Replay => Some(Event::ReplayAnswer(true)),
        }
    }

    fn options_press(&mut self, name: &str) -> Option<Event> {
        // A click on the port entry gives it the focus; anywhere else
        // takes it away.
        if name == FIREWALL_ENTRY {
            if self.firewall_entry.is_none() {
                self.firewall_entry = Some(self.firewall_text().unwrap_or_default());
            }
            self.set_firewall_text();
            return None;
        }
        if let Some(text) = self.firewall_entry.clone() {
            if let Some(s) = self
                .options
                .as_mut()
                .and_then(|o| o.state_of(FIREWALL_ENTRY))
            {
                s.text = Some(text);
            }
        }
        // Accepting reads the entry as typed, then drops the focus.
        if name != "ButtonAccept" {
            self.firewall_entry = None;
        }
        match name {
            "ButtonBack" => {
                self.close_options();
                None
            }
            "ButtonAccept" => {
                let settings = self.accept();
                self.close_options();
                match self.pending_mod {
                    Some((now, picked)) if picked != now => Some(Event::SwitchMod(picked)),
                    _ => Some(Event::Applied(settings)),
                }
            }
            MOD_BUTTON if self.pending_mod.is_some() => {
                let (now, was) = self.pending_mod?;
                let picked = was.other();
                self.pending_mod = Some((now, picked));
                if let Some(s) = self.options.as_mut().and_then(|o| o.state_of(MOD_BUTTON)) {
                    s.text = Some(mod_label(picked));
                }
                None
            }
            "ButtonDefaults" => {
                self.set_defaults();
                None
            }
            // `acceptAdvancedOptions`.
            "ButtonAdvanceAccept" => {
                if let Some(o) = &mut self.options {
                    o.hide(ADVANCED_WINDOW, true);
                }
                None
            }
            // `cancelAdvancedOptions`: the detail goes back to the level
            // in force.
            "ButtonAdvanceBack" => {
                let at_open = self.detail_at_open;
                if let Some(o) = &mut self.options {
                    if let Some(s) = o.state_of(DETAIL_COMBO) {
                        s.selected = Some(at_open);
                    }
                    o.hide(ADVANCED_WINDOW, true);
                }
                None
            }
            _ if name == UNLOCK_FPS || ADVANCED_CHECKS.iter().any(|(n, _, _)| *n == name) => {
                if let Some(s) = self.options.as_mut().and_then(|o| o.state_of(name)) {
                    s.checked = !s.checked;
                }
                None
            }
            // `GadgetCheckBox`'s click toggles it.
            _ if OPTIONS_CHECKS.iter().any(|(n, _)| *n == name) => {
                if let Some(s) = self.options.as_mut().and_then(|o| o.state_of(name)) {
                    s.checked = !s.checked;
                }
                None
            }
            _ => None,
        }
    }

    /// Moves an options slider, as a scripted run does.
    pub fn set_slider(&mut self, name: &str, value: i32) {
        if let Some(s) = self.options.as_mut().and_then(|o| o.state_of(name)) {
            s.value = value;
        }
    }

    /// The mouse moves with a slider held: `GSM_SLIDER_TRACK`.
    pub fn drag(&mut self, p: [f32; 2], w: f32, h: f32) {
        // A held push button the mouse left comes up without clicking.
        if let Some(top) = self.top_mut() {
            top.track(p, w, h);
        }
        let (Some(i), Some(o)) = (self.dragging, &mut self.options) else {
            return;
        };
        o.state[i].value = o.slider_value_at(i, p[0], w, h);
    }

    pub fn release(&mut self) {
        self.dragging = None;
    }

    /// Escape. In a game it is `ToggleQuitMenu`; in the shell it backs out
    /// of the options (`OptionsMenuInput`'s `KEY_ESC`) or a message box.
    pub fn escape(&mut self, in_game: bool) -> Option<Event> {
        if let (Some(m), None) = (&mut self.save_menu, &self.popup) {
            let request = m.escape();
            return self.save_request(request);
        }
        if in_game {
            return self.toggle_quit_menu();
        }
        if self.options_open {
            self.close_options();
        } else if let Some(popup) = self.popup.take() {
            return (popup.confirm == Confirm::Replay).then_some(Event::ReplayAnswer(false));
        }
        None
    }

    /// The menus up, bottom to top; only the topmost hilites under the
    /// cursor.
    pub fn draw(&self, frame: &mut HudFrame, w: f32, h: f32, cursor: [f32; 2]) {
        self.screen.set([w, h]);
        let none = [-1.0, -1.0];
        let top = if self.popup.is_some() {
            2
        } else if self.save_menu.is_some() {
            3
        } else if self.options_open {
            1
        } else {
            0
        };
        if self.quit_open {
            if let Some(q) = &self.quit_menu {
                q.draw(frame, w, h, if top == 0 { cursor } else { none });
            }
        }
        if self.options_open {
            if let Some(o) = &self.options {
                o.draw(frame, w, h, if top == 1 { cursor } else { none });
            }
        }
        if let Some(m) = &self.save_menu {
            m.layout
                .draw(frame, w, h, if top == 3 { cursor } else { none });
        }
        if let Some(popup) = &self.popup {
            popup.layout.draw(frame, w, h, cursor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_replay_lists_question_answers_through_the_message_box() {
        use crate::wnd::{State, Window};
        let mut m = Menus::new(None);
        assert!(!m.confirm_replay(true), "no layout, no box");
        let mut l = Layout::default();
        l.windows = [
            "ButtonOk",
            "ButtonCancel",
            "ButtonYes",
            "ButtonNo",
            "StaticTextTitle",
        ]
        .iter()
        .map(|n| Window {
            name: (*n).into(),
            kind: "PUSHBUTTON".into(),
            enabled: true,
            ..Window::default()
        })
        .collect();
        l.state = vec![State::default(); l.windows.len()];
        m.message_box = Some(l);
        assert!(m.confirm_replay(true));
        assert!(m.is_open());
        assert_eq!(m.press("ButtonNo"), Some(Event::ReplayAnswer(false)));
        assert!(!m.is_open());
        assert!(m.confirm_replay(false));
        assert_eq!(m.press("ButtonYes"), Some(Event::ReplayAnswer(true)));
        assert!(m.confirm_replay(false));
        assert_eq!(m.escape(false), Some(Event::ReplayAnswer(false)));
        assert!(!m.is_open());
    }

    /// An options layout of the detail combo, the hidden advanced panel
    /// holding the 3D shadows box and its back button, and Accept.
    fn detail_options() -> Layout {
        use crate::wnd::{State, Window};
        let window = |name: &str, kind: &str, rect: [i32; 4], parent: Option<usize>| Window {
            name: name.into(),
            kind: kind.into(),
            parent,
            rect,
            resolution: [800, 600],
            enabled: true,
            max_display: 4,
            ..Window::default()
        };
        let mut l = Layout::default();
        l.windows = vec![
            window(DETAIL_COMBO, "COMBOBOX", [100, 100, 300, 120], None),
            Window {
                hidden: true,
                ..window(ADVANCED_WINDOW, "USER", [400, 100, 700, 500], None)
            },
            window("Check3DShadows", "CHECKBOX", [420, 120, 600, 140], Some(1)),
            window(
                "ButtonAdvanceBack",
                "PUSHBUTTON",
                [420, 400, 600, 430],
                Some(1),
            ),
            window("ButtonAccept", "PUSHBUTTON", [100, 500, 300, 530], None),
        ];
        l.state = vec![State::default(); l.windows.len()];
        l
    }

    #[test]
    fn the_detail_combo_drops_its_list_and_custom_shows_the_advanced_options() {
        let mut m = Menus::new(None);
        m.prefs = Prefs::default();
        m.path = None;
        m.options = Some(detail_options());
        m.open_options_for(None, false);
        let (w, h) = (800.0, 600.0);
        let o = |m: &Menus| m.options.clone().unwrap();
        // A point on the dropped list's row `item`.
        let row = |m: &Menus, item: usize| -> [f32; 2] {
            let l = o(m);
            (100..300)
                .map(|y| [150.0, y as f32])
                .find(|&p| l.hit(p, w, h) == Some((0, Some(item))))
                .expect("the row is shown")
        };
        assert_eq!(
            o(&m).state[0].selected,
            Some(0),
            "High without a preference"
        );
        assert!(!o(&m).visible(1), "the advanced panel starts hidden");
        // A click on the box drops its list (`GadgetComboBoxInput`).
        m.click([150.0, 110.0], w, h);
        assert_eq!(o(&m).open, Some(0));
        // The fourth row, Custom, chooses and shows the advanced options.
        m.click(row(&m, CUSTOM_DETAIL), w, h);
        assert_eq!(o(&m).open, None);
        assert_eq!(o(&m).state[0].selected, Some(CUSTOM_DETAIL));
        assert!(o(&m).visible(2), "showAdvancedOptions");
        // The High preset's 3D shadows, toggled off.
        let shadows = o(&m).state[2].checked;
        m.click([450.0, 130.0], w, h);
        assert_eq!(o(&m).state[2].checked, !shadows);
        // Accept writes the custom settings and the new level.
        m.press("ButtonAccept");
        assert_eq!(m.prefs.get("StaticGameLOD"), Some("Custom"));
        let want = if shadows { "no" } else { "yes" };
        assert_eq!(m.prefs.get("UseShadowVolumes"), Some(want));
        // Reopened at Custom; the advanced panel's back puts the detail
        // back at the level in force.
        m.open_options_for(None, false);
        assert_eq!(o(&m).state[0].selected, Some(CUSTOM_DETAIL));
        assert_eq!(o(&m).state[2].checked, !shadows, "the preference");
        m.click([150.0, 110.0], w, h);
        m.click(row(&m, 0), w, h);
        assert_eq!(o(&m).state[0].selected, Some(0));
        assert!(!o(&m).visible(2), "High shows no advanced options");
    }

    fn defaults() -> Defaults {
        Defaults {
            relative_2d: -0.25,
            sound: 0.8,
            sound_3d: 0.7,
            speech: 0.6,
            music: 0.5,
            scroll: 0.5,
        }
    }

    #[test]
    fn preferences_read_and_write_as_retail_does() {
        let p = Prefs::parse("  ScrollFactor =  40 \nMusicVolume=70\nbroken line\n = 3\nEmpty =\n");
        assert_eq!(p.get("ScrollFactor"), Some("40"));
        assert_eq!(p.get("MusicVolume"), Some("70"));
        assert_eq!(p.entries.len(), 2);
        // Written back in key order.
        assert_eq!(p.to_text(), "MusicVolume = 70\nScrollFactor = 40\n");
    }

    #[test]
    fn missing_preferences_fall_back_on_the_defaults() {
        let s = Settings::from_prefs(&Prefs::default(), &defaults());
        assert_eq!(s.scroll_factor, 0.5);
        assert_eq!(s.volumes.music, 0.5);
        // A negative relative volume lowers the 2D sound.
        assert!((s.volumes.sound - 0.8 * 0.75).abs() < 1e-6);
        assert!((s.volumes.sound_3d - 0.7).abs() < 1e-6);
        assert!((s.volumes.speech - 0.6).abs() < 1e-6);
        let p = Prefs::parse("ScrollFactor = 250\nVoiceVolume = -5\nSFXVolume = 33.5x\n");
        let s = Settings::from_prefs(&p, &defaults());
        assert_eq!(s.scroll_factor, 1.0);
        assert_eq!(s.volumes.speech, 0.0);
        assert!((s.volumes.sound - 0.335).abs() < 1e-6);
    }

    #[test]
    fn accepting_saves_the_sliders_as_save_options_does() {
        let (mut prefs, mut settings) = (
            Prefs::default(),
            Settings::from_prefs(&Prefs::default(), &defaults()),
        );
        save_sliders(&mut prefs, &mut settings, -0.25, [30, 80, 60, 40]);
        assert_eq!(settings.scroll_factor, 0.3);
        assert_eq!(settings.volumes.music, 0.8);
        assert!((settings.volumes.sound - 0.45).abs() < 1e-6);
        assert!((settings.volumes.sound_3d - 0.6).abs() < 1e-6);
        assert_eq!(settings.volumes.speech, 0.4);
        assert_eq!(
            prefs.to_text(),
            "MusicVolume = 80\nSFX3DVolume = 60\nSFXVolume = 45\nScrollFactor = 30\nVoiceVolume = 40\n"
        );
        // Read back, they give the same settings.
        let again = Settings::from_prefs(&Prefs::parse(&prefs.to_text()), &defaults());
        assert_eq!(again.scroll_factor, settings.scroll_factor);
        assert!((again.volumes.sound - settings.volumes.sound).abs() < 1e-6);
    }

    #[test]
    fn c_number_parsing() {
        assert_eq!(atoi(" 42abc"), 42);
        assert_eq!(atoi("-7"), -7);
        assert_eq!(atoi("x"), 0);
        assert_eq!(atof("12.5%"), 12.5);
        assert_eq!(atof("nope"), 0.0);
    }

    #[test]
    fn the_quit_menu_toggles_and_confirms() {
        let mut m = Menus::new(None);
        // Without the layouts nothing comes up.
        assert_eq!(m.toggle_quit_menu(), None);
        assert!(!m.is_open());
        m.quit_menu = Some(Layout::default());
        assert_eq!(m.toggle_quit_menu(), Some(Event::Pause));
        assert!(m.is_open());
        assert_eq!(m.confirmed(Confirm::Restart), Some(Event::Restart));
        assert!(!m.is_open());
        assert_eq!(m.escape(true), Some(Event::Pause));
        assert_eq!(m.escape(true), Some(Event::Resume));
    }

    #[test]
    fn the_mod_button_applies_a_pick_when_accepted() {
        use crate::mod_choice::Choice;
        let mut m = Menus::new(None);
        m.path = None;
        // Offered: each press flips the pick; back and accept differ.
        m.open_options_for(Some(Choice::Stock), false);
        assert_eq!(m.pending_mod, Some((Choice::Stock, Choice::Stock)));
        assert_eq!(m.options_press(MOD_BUTTON), None);
        assert_eq!(m.pending_mod, Some((Choice::Stock, Choice::ShockWave)));
        assert_eq!(
            m.options_press("ButtonAccept"),
            Some(Event::SwitchMod(Choice::ShockWave))
        );
        // Picked and picked back: nothing to restart.
        m.open_options_for(Some(Choice::ShockWave), false);
        m.options_press(MOD_BUTTON);
        m.options_press(MOD_BUTTON);
        assert!(matches!(
            m.options_press("ButtonAccept"),
            Some(Event::Applied(_))
        ));
        // A pick the player backs out of is dropped with the screen.
        m.open_options_for(Some(Choice::Stock), false);
        m.options_press(MOD_BUTTON);
        assert_eq!(m.options_press("ButtonBack"), None);
        m.open_options_for(Some(Choice::Stock), false);
        assert_eq!(m.pending_mod, Some((Choice::Stock, Choice::Stock)));
        // Not offered (in a game, or without ShockWave): the button is inert.
        m.open_options_for(None, true);
        assert_eq!(m.options_press(MOD_BUTTON), None);
        assert!(matches!(
            m.options_press("ButtonAccept"),
            Some(Event::Applied(_))
        ));
    }

    #[test]
    fn the_firewall_port_entry_takes_digits_and_saves_the_override() {
        let mut m = Menus::new(None);
        m.path = None;
        m.options_open = true;
        // Typing goes nowhere until the entry has the focus.
        m.type_text("12");
        assert_eq!(m.firewall_entry, None);
        assert_eq!(m.options_press(FIREWALL_ENTRY), None);
        m.type_text("80a8\u{8}0");
        assert_eq!(m.firewall_entry.as_deref(), Some("800"));
        assert!(matches!(
            m.options_press("ButtonAccept"),
            Some(Event::Applied(_))
        ));
        assert_eq!(m.firewall_port_override, 800);
        assert_eq!(m.prefs.get("FirewallPortOverride"), Some("800"));
        // Out of range is 0, as `getFirewallPortOverride` reads it back.
        let mut p = Prefs::default();
        p.set("FirewallPortOverride", 70000);
        assert_eq!(firewall_port_pref(&p), 0);
    }

    #[test]
    fn a_push_button_clicks_as_it_goes_down() {
        use crate::wnd::{State, Window};
        let window = |name: &str, kind: &str, rect| Window {
            name: name.into(),
            kind: kind.into(),
            rect,
            resolution: [800, 600],
            enabled: true,
            ..Window::default()
        };
        let mut layout = Layout::default();
        layout.windows = vec![
            window("Parent", "USER", [0, 0, 800, 600]),
            window("ButtonReturn", "PUSHBUTTON", [100, 100, 200, 140]),
            window("Slider", "HORZSLIDER", [100, 200, 200, 220]),
        ];
        layout.state = vec![State::default(); 3];
        let mut m = Menus::new(None);
        m.quit_menu = Some(layout);
        // Nothing is up: no click.
        assert!(!m.clicks([150.0, 120.0], 800.0, 600.0));
        assert_eq!(m.toggle_quit_menu(), Some(Event::Pause));
        assert!(m.clicks([150.0, 120.0], 800.0, 600.0));
        assert!(!m.clicks([150.0, 210.0], 800.0, 600.0));
        assert!(!m.clicks([10.0, 10.0], 800.0, 600.0));
    }
}
