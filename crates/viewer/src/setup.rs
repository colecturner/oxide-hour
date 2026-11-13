// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp and
// SkirmishMapSelectMenu.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The shell `play` opens with, built from retail's layouts: the main
//! menu (`MainMenu.wnd`, its single player drop-down), the skirmish setup
//! (`SkirmishGameOptionsMenu.wnd`: the player slots with their side,
//! colour and difficulty, the starting cash and the map) and the map list
//! (`SkirmishMapSelectMenu.wnd`). Retail slides its menus in and out; this
//! one swaps them at once. Only what the port's two-seat skirmish can play
//! is enabled: one computer opponent in slot 1, no teams, no superweapon
//! limit, and the main menu's other entries (campaigns, multiplayer,
//! replays, options, credits) are greyed. A colour left on "Random" keeps
//! the port's fixed slot colour, as the start positions keep slot order.

use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::hud::{HudFrame, HudTexture, ImageRef};
use crate::wnd::Layout;
use iron_dunes_data::game_text::GameText;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;

/// The HUD texture id of the selected map's preview.
pub const PREVIEW_TEXTURE: u32 = 0xFFFE_0001;
/// The shell's first image texture id, clear of a game's.
const SHELL_TEXTURES: u32 = 0x4000_0000;

/// The playable sides (`PlayerTemplate.ini`'s `PlayableSide = Yes`, the
/// boss general aside).
pub const FACTIONS: [&str; 12] = [
    "FactionAmerica",
    "FactionChina",
    "FactionGLA",
    "FactionAmericaSuperWeaponGeneral",
    "FactionAmericaLaserGeneral",
    "FactionAmericaAirForceGeneral",
    "FactionChinaTankGeneral",
    "FactionChinaInfantryGeneral",
    "FactionChinaNukeGeneral",
    "FactionGLAToxinGeneral",
    "FactionGLADemolitionGeneral",
    "FactionGLAStealthGeneral",
];

/// `SLOT_EASY_AI`, `SLOT_MED_AI` and `SLOT_BRUTAL_AI`'s labels.
const AI_LABELS: [&str; 3] = ["GUI:EasyAI", "GUI:MediumAI", "GUI:HardAI"];

/// A map the list offers.
#[derive(Debug, Clone, PartialEq)]
pub struct MapEntry {
    /// The archive path, which `--map` matches.
    pub file: String,
    pub label: String,
    pub players: i32,
}

/// What the player chose.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub map: String,
    pub faction: String,
    pub ai_faction: String,
    pub difficulty: i32,
    /// Each slot's multiplayer colour, `None` for "Random".
    pub colors: [Option<usize>; 2],
    pub starting_cash: Option<u32>,
}

/// What a click or key asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Start(Choice),
    Quit,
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
    Options,
    MapSelect,
}

pub struct Setup {
    pub maps: Vec<MapEntry>,
    pub map: usize,
    pub faction: usize,
    pub ai_faction: usize,
    pub difficulty: i32,
    /// The colour combo's choice per slot: 0 is "Random", then the colours.
    pub colors: [usize; 2],
    /// The starting cash choices and the one chosen.
    cash: Vec<u32>,
    pub cash_choice: usize,
    /// The colours' names and values.
    colour_names: Vec<(String, [u8; 4])>,
    side_names: Vec<String>,
    pub screen: Screen,
    /// The map before the map list opened, for its cancel.
    map_before: usize,
    /// Started: the screen says the map is loading.
    pub starting: bool,
    fs: Option<FileSystem>,
    images: Option<ImageLoader>,
    text: Option<Text>,
    main: Option<Layout>,
    options: Option<Layout>,
    map_select: Option<Layout>,
    user_name: String,
    /// The map whose preview the HUD has, and its picture's size.
    preview: Option<(usize, Option<(u32, u32)>)>,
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

/// The main menu's entries this port does not have.
const MAIN_UNAVAILABLE: [&str; 9] = [
    "ButtonMultiplayer",
    "ButtonLoadReplay",
    "ButtonOptions",
    "ButtonCredits",
    "ButtonUSA",
    "ButtonGLA",
    "ButtonChina",
    "ButtonChallenge",
    "ButtonCustomMission",
];

impl Setup {
    /// The multiplayer maps of two or more players from `MapCache.ini`,
    /// named as the game names them, the layouts and the defaults.
    pub fn new(
        mut fs: Option<FileSystem>,
        text: Option<&GameText>,
        map: Option<&str>,
        faction: &str,
        ai_faction: &str,
        difficulty: i32,
    ) -> Self {
        let mut maps = Vec::new();
        let mut settings = iron_dunes_data::GameData::default();
        if let Some(fs) = &mut fs {
            let mut data = iron_dunes_data::GameData::default();
            let mut bytes = Vec::new();
            if matches!(fs.copy(b"Maps\\MapCache.ini", &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
            for (key, meta) in &data.map_cache {
                if !meta.is_multiplayer || meta.num_players < 2 {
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
                maps.push(MapEntry {
                    file,
                    label,
                    players: meta.num_players,
                });
            }
            for name in [
                &b"Data\\INI\\Default\\Multiplayer.ini"[..],
                b"Data\\INI\\Multiplayer.ini",
            ] {
                let mut bytes = Vec::new();
                if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                    let _ = settings.load_ini(&bytes, LoadType::Overwrite, None);
                }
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
        let fetch = |label: &str, fallback: &str| match text {
            Some(t) => {
                let (s, found) = t.fetch(label.as_bytes());
                if found {
                    String::from_utf16_lossy(&s)
                } else {
                    fallback.to_owned()
                }
            }
            None => fallback.to_owned(),
        };
        let side_names = FACTIONS
            .iter()
            .map(|f| fetch(&format!("INI:{f}"), f.trim_start_matches("Faction")))
            .collect();
        let mp = &settings.multiplayer;
        let mut colour_names = vec![(fetch("GUI:???", "???"), [255; 4])];
        for c in &mp.colors {
            let name = String::from_utf8_lossy(&c.tooltip_name).into_owned();
            let argb = c.color;
            colour_names.push((
                fetch(&name, &name),
                [(argb >> 16) as u8, (argb >> 8) as u8, argb as u8, 255],
            ));
        }
        let cash = if mp.starting_money.is_empty() {
            vec![10000]
        } else {
            mp.starting_money.clone()
        };
        let cash_choice = mp
            .default_starting_money
            .and_then(|d| cash.iter().position(|&c| c == d))
            .unwrap_or(0);
        let side = |name: &str| FACTIONS.iter().position(|f| *f == name).unwrap_or(0);
        let (images, gui_text, main, options, map_select) = match &mut fs {
            Some(fs) => {
                let mut images = ImageLoader::new(fs).numbered_from(SHELL_TEXTURES);
                let gui_text = Text::load(fs);
                let mut load = |name: &[u8]| Layout::load(fs, &mut images, &gui_text, name);
                let main = load(b"Window\\Menus\\MainMenu.wnd");
                let options = load(b"Window\\Menus\\SkirmishGameOptionsMenu.wnd");
                let map_select = load(b"Window\\Menus\\SkirmishMapSelectMenu.wnd");
                (Some(images), Some(gui_text), main, options, map_select)
            }
            None => (None, None, None, None, None),
        };
        let mut setup = Self {
            maps,
            map: selected,
            faction: side(faction),
            ai_faction: side(ai_faction),
            difficulty: difficulty.clamp(0, 2),
            colors: [0, 0],
            cash,
            cash_choice,
            colour_names,
            side_names,
            screen: Screen::Main { single: false },
            map_before: selected,
            starting: false,
            fs,
            images,
            text: gui_text,
            main,
            options,
            map_select,
            user_name: crate::play::machine_name().unwrap_or_else(|| "Player".to_owned()),
            preview: None,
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

    /// `SkirmishGameOptionsMenuInit`'s gadgets: the slot combo boxes, the
    /// starting cash, the honors and what the port does not play.
    fn init_options(&mut self) {
        let text_colour = [255, 255, 255, 255];
        let ai: Vec<(String, [u8; 4])> = AI_LABELS
            .iter()
            .map(|l| (self.fetch(l), text_colour))
            .collect();
        let closed = vec![(self.fetch("GUI:Closed"), text_colour)];
        let sides: Vec<(String, [u8; 4])> = self
            .side_names
            .iter()
            .map(|s| (s.clone(), text_colour))
            .collect();
        let colours = self.colour_names.clone();
        let team = vec![("-".to_owned(), text_colour)];
        let format = self.fetch("GUI:StartingMoneyFormat");
        let cash: Vec<(String, [u8; 4])> = self
            .cash
            .iter()
            .map(|&c| (money(&format, c), text_colour))
            .collect();
        let name = self.user_name.clone();
        let Some(o) = &mut self.options else { return };
        for slot in 0..8 {
            let open = slot < 2;
            let set = |o: &mut Layout, name: &str, items: &[(String, [u8; 4])]| {
                if let Some(s) = o.state_of(name) {
                    s.items = items.to_vec();
                    s.selected = Some(0);
                    s.disabled = !open;
                }
            };
            if slot > 0 {
                set(
                    o,
                    &format!("ComboBoxPlayer{slot}"),
                    if slot == 1 { &ai } else { &closed },
                );
            }
            // A closed slot's player box still opens (on `Closed` alone
            // here: the port seats one computer player).
            if let Some(s) = o.state_of(&format!("ComboBoxPlayer{slot}")) {
                s.disabled = false;
            }
            set(o, &format!("ComboBoxColor{slot}"), &colours);
            set(o, &format!("ComboBoxPlayerTemplate{slot}"), &sides);
            set(o, &format!("ComboBoxTeam{slot}"), &team);
            if let Some(s) = o.state_of(&format!("ComboBoxTeam{slot}")) {
                s.disabled = true;
            }
            // The start spots sit on the preview where the map puts them;
            // this port starts each slot in its order.
            o.hide(&format!("ButtonMapStartPosition{slot}"), true);
        }
        if let Some(s) = o.state_of("ComboBoxStartingCash") {
            s.items = cash;
        }
        if let Some(s) = o.state_of("TextEntryPlayerName") {
            s.text = Some(name);
        }
        if let Some(s) = o.state_of("CheckboxLimitSuperweapons") {
            s.disabled = true;
        }
        for honor in ["LossesValue", "WinsValue", "StreakValue", "BestStreakValue"] {
            if let Some(s) = o.state_of(&format!("StaticText{honor}")) {
                s.text = Some("0".to_owned());
            }
        }
        if let Some(s) = o.state_of("StaticTextGameSpeed") {
            s.text = Some("30".to_owned());
        }
    }

    /// The choices into the layouts' gadgets (`updateSkirmishGameOptions`).
    fn sync(&mut self) {
        let map = self
            .maps
            .get(self.map)
            .map(|m| m.label.clone())
            .unwrap_or_default();
        let preview = self.preview.and_then(|(_, size)| size).map(|_| ImageRef {
            texture: PREVIEW_TEXTURE,
            lo: [0.0, 0.0],
            hi: [1.0, 1.0],
        });
        let (faction, ai_faction, difficulty) = (self.faction, self.ai_faction, self.difficulty);
        let (colors, cash) = (self.colors, self.cash_choice);
        let (labels, selected) = (
            self.maps
                .iter()
                .map(|m| (m.label.clone(), [255, 255, 255, 255]))
                .collect::<Vec<_>>(),
            self.map,
        );
        if let Some(o) = &mut self.options {
            let mut pick = |name: &str, k: usize| {
                if let Some(s) = o.state_of(name) {
                    s.selected = Some(k);
                }
            };
            pick("ComboBoxPlayer1", difficulty as usize);
            pick("ComboBoxPlayerTemplate0", faction);
            pick("ComboBoxPlayerTemplate1", ai_faction);
            pick("ComboBoxColor0", colors[0]);
            pick("ComboBoxColor1", colors[1]);
            pick("ComboBoxStartingCash", cash);
            if let Some(s) = o.state_of("TextEntryMapDisplay") {
                s.text = Some(map);
            }
            if let Some(s) = o.state_of("MapWindow") {
                s.picture = preview;
            }
        }
        if let Some(m) = &mut self.map_select {
            if let Some(s) = m.state_of("ListboxMap") {
                s.items = labels;
                s.selected = Some(selected);
            }
            if let Some(s) = m.state_of("RadioButtonSystemMaps") {
                s.checked = true;
            }
            if let Some(s) = m.state_of("RadioButtonUserMaps") {
                s.disabled = true;
            }
            if let Some(s) = m.state_of("WinMapPreview") {
                s.picture = preview;
            }
            for slot in 0..8 {
                m.hide(&format!("ButtonMapStartPosition{slot}"), true);
            }
        }
        if let Some(main) = &mut self.main {
            let single = matches!(self.screen, Screen::Main { single: true });
            main.hide("MapBorder", !single);
            main.hide("MapBorder2", single);
        }
    }

    /// The choice as it stands.
    pub fn choice(&self) -> Option<Choice> {
        let map = self.maps.get(self.map)?;
        Some(Choice {
            map: map.file.clone(),
            faction: FACTIONS[self.faction].to_owned(),
            ai_faction: FACTIONS[self.ai_faction].to_owned(),
            difficulty: self.difficulty,
            colors: self.colors.map(|c| c.checked_sub(1)),
            starting_cash: self.cash.get(self.cash_choice).copied(),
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
        self.screen = Screen::Main { single: false };
        for layout in [&mut self.main, &mut self.options, &mut self.map_select]
            .into_iter()
            .flatten()
        {
            layout.open = None;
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
            Screen::Main { .. } => self.main.as_ref(),
            Screen::Options => self.options.as_ref(),
            Screen::MapSelect => self.map_select.as_ref(),
        }
    }

    fn layout_mut(&mut self) -> Option<&mut Layout> {
        match self.screen {
            Screen::Main { .. } => self.main.as_mut(),
            Screen::Options => self.options.as_mut(),
            Screen::MapSelect => self.map_select.as_mut(),
        }
    }

    /// A left click at `p` on a `w` by `h` window: the gadget's
    /// `GBM_SELECTED` or `GCM_SELECTED` as the menus' system callbacks take
    /// them.
    pub fn click(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        if self.starting {
            return None;
        }
        self.sync();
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
                    self.combo_selected(&name, item);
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
        let action = match (self.screen, name.as_str()) {
            (Screen::Main { .. }, "ButtonSinglePlayer") => {
                self.screen = Screen::Main { single: true };
                None
            }
            (Screen::Main { .. }, "ButtonSingleBack") => {
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Main { .. }, "ButtonSkirmish") => {
                self.screen = Screen::Options;
                None
            }
            (Screen::Main { .. }, "ButtonExit") => Some(Action::Quit),
            (Screen::Options, "ButtonBack") => {
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Options, "ButtonSelectMap") => {
                self.map_before = self.map;
                self.screen = Screen::MapSelect;
                None
            }
            (Screen::Options, "ButtonStart") => self.start(),
            (Screen::MapSelect, "ListboxMap") => {
                if let Some(k) = row.filter(|&k| k < self.maps.len()) {
                    self.map = k;
                }
                None
            }
            (Screen::MapSelect, "ButtonOK") => {
                self.screen = Screen::Options;
                None
            }
            (Screen::MapSelect, "ButtonBack") => {
                self.map = self.map_before;
                self.screen = Screen::Options;
                None
            }
            _ => None,
        };
        self.sync();
        action
    }

    /// `GCM_SELECTED` of a combo box's row.
    fn combo_selected(&mut self, name: &str, item: usize) {
        match name {
            "ComboBoxPlayer1" => self.difficulty = item.min(2) as i32,
            "ComboBoxPlayerTemplate0" => self.faction = item.min(FACTIONS.len() - 1),
            "ComboBoxPlayerTemplate1" => self.ai_faction = item.min(FACTIONS.len() - 1),
            "ComboBoxColor0" | "ComboBoxColor1" => {
                let slot = usize::from(name.ends_with('1'));
                // `handleColorSelection`: a colour another slot has is
                // refused.
                let other = self.colors[1 - slot];
                if item == 0 || item != other {
                    self.colors[slot] = item.min(self.colour_names.len() - 1);
                }
            }
            "ComboBoxStartingCash" => self.cash_choice = item.min(self.cash.len() - 1),
            _ => {}
        }
    }

    /// The start: the choice, and the screen waits for the map.
    pub fn start(&mut self) -> Option<Action> {
        let choice = self.choice()?;
        self.starting = true;
        Some(Action::Start(choice))
    }

    /// Enter: the screen's default button.
    pub fn enter(&mut self) -> Option<Action> {
        match self.screen {
            Screen::Main { .. } => {
                self.screen = Screen::Options;
                None
            }
            Screen::Options => self.start(),
            Screen::MapSelect => {
                self.screen = Screen::Options;
                None
            }
        }
    }

    /// Escape: the screen's back button, quitting from the main menu.
    pub fn escape(&mut self) -> Option<Action> {
        if let Some(layout) = self.layout_mut() {
            if layout.open.take().is_some() {
                return None;
            }
        }
        match self.screen {
            Screen::Main { single: true } | Screen::Options => {
                self.screen = Screen::Main { single: false };
            }
            Screen::MapSelect => {
                self.map = self.map_before;
                self.screen = Screen::Options;
            }
            Screen::Main { single: false } => return Some(Action::Quit),
        }
        self.sync();
        None
    }

    /// The arrow keys move the map list's selection.
    pub fn step(&mut self, d: i32, h: f32) {
        if self.screen == Screen::MapSelect && !self.maps.is_empty() {
            self.map = (self.map as i32 + d).clamp(0, self.maps.len() as i32 - 1) as usize;
            self.scroll_to_map(h);
        }
    }

    fn scroll_to_map(&mut self, h: f32) {
        let map = self.map;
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
        let screen = self.screen;
        let Some(layout) = self.layout_mut() else {
            return;
        };
        let target = layout.open.or_else(|| {
            (screen == Screen::MapSelect)
                .then(|| layout.find("ListboxMap"))
                .flatten()
        });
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
        self.sync();
        frame.rect(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 1.0]);
        // The shell map stands behind every menu; its stand-in is the main
        // menu's backdrop.
        if self.screen != (Screen::Main { single: false })
            && self.screen != (Screen::Main { single: true })
        {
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
        if self.screen == Screen::MapSelect {
            if let Some(options) = &self.options {
                let mut under = options.clone();
                under.open = None;
                for name in UNDER_MAP_SELECT {
                    under.hide(name, true);
                }
                for slot in 0..8 {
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
        }
        let cursor = if self.starting { [-1.0, -1.0] } else { cursor };
        match self.layout() {
            Some(layout) => layout.draw(frame, w, h, cursor),
            None => {
                frame.text(
                    40.0,
                    40.0,
                    2.0,
                    "THE SHELL LAYOUTS ARE MISSING",
                    [1.0, 0.3, 0.3, 1.0],
                );
            }
        }
        if self.starting {
            let label = self.fetch("GUI:LoadingMapPleaseWait");
            let label = if label.contains("MISSING") {
                "Loading...".to_owned()
            } else {
                label
            };
            let scale = 2.0 * h / 800.0;
            let tw = HudFrame::text_width(&label, scale);
            frame.rect(
                0.0,
                h / 2.0 - 30.0 * scale,
                w,
                60.0 * scale,
                [0.0, 0.0, 0.0, 0.8],
            );
            frame.text(
                (w - tw) / 2.0,
                h / 2.0 - 4.0 * scale,
                scale,
                &label,
                [1.0, 1.0, 1.0, 1.0],
            );
        }
    }
}

/// `GUI:StartingMoneyFormat` (`%d`) of an amount.
fn money(format: &str, amount: u32) -> String {
    if format.contains("%d") {
        format.replacen("%d", &amount.to_string(), 1)
    } else {
        amount.to_string()
    }
}

fn folder_name(file: &str) -> String {
    file.rsplit(['\\', '/']).nth(1).unwrap_or(file).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Setup {
        let mut s = Setup::new(None, None, None, "FactionChina", "FactionGLA", 1);
        s.maps = ["Alpha", "Bravo", "Tournament Desert"]
            .iter()
            .map(|n| MapEntry {
                file: format!("maps\\{0}\\{0}.map", n.to_lowercase()),
                label: (*n).into(),
                players: 2,
            })
            .collect();
        s
    }

    #[test]
    fn the_choice_follows_the_sides_colours_and_cash() {
        let mut s = setup();
        s.map = 1;
        s.combo_selected("ComboBoxPlayerTemplate0", 2);
        s.combo_selected("ComboBoxPlayerTemplate1", 1);
        s.combo_selected("ComboBoxPlayer1", 2);
        s.colour_names = vec![
            ("?".into(), [255; 4]),
            ("Gold".into(), [255; 4]),
            ("Red".into(), [255; 4]),
        ];
        s.combo_selected("ComboBoxColor0", 2);
        // Slot 0 has red: slot 1 cannot take it.
        s.combo_selected("ComboBoxColor1", 2);
        assert_eq!(s.colors, [2, 0]);
        let Some(Action::Start(choice)) = s.start() else {
            panic!("a start");
        };
        assert_eq!(
            choice,
            Choice {
                map: "maps\\bravo\\bravo.map".into(),
                faction: "FactionGLA".into(),
                ai_faction: "FactionChina".into(),
                difficulty: 2,
                colors: [Some(1), None],
                starting_cash: Some(10000),
            }
        );
        assert!(s.starting);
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
