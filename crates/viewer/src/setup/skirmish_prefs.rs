//! `SkirmishPreferences`: the skirmish setup the player last left or
//! started, in `Skirmish.ini` beside `Options.ini`
//! (`SkirmishGameOptionsMenu.cpp`).
//!
//! `SkirmishGameOptionsMenuInit` reads it back: our slot's name
//! (`UserName`, quoted-printable; else the machine's name), colour and
//! faction, the slots as they stood (`SlotList`, `GameInfoToAsciiString`),
//! the starting cash, the superweapon restriction, the map and the game
//! speed (`FPS`, 15 to 61). `SkirmishPreferences::write` stores them all
//! as the player goes back to the main menu or starts the game. Keys the
//! port does not use stay as the file has them.

use super::{Screen, Setup};
use crate::menus::Prefs;
use iron_dunes_formats::game_info::{
    parse_ascii_string_to_game_info_with_labels, GameInfo, GameInfoLimits, GameInfoPaths,
    SlotLabels, SlotState,
};

/// `Skirmish.ini` beside `Options.ini`.
fn path() -> Option<std::path::PathBuf> {
    Some(crate::menus::options_path()?.with_file_name("Skirmish.ini"))
}

/// C's `atoi`, as `UserPreferences::getInt` and the getters read.
fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'-') => (-1, &s[1..]),
        Some(b'+') => (1, &s[1..]),
        _ => (1, s),
    };
    let end = digits
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(digits.len());
    sign * digits[..end].parse::<i32>().unwrap_or(0)
}

impl Setup {
    fn slot_labels(&self) -> SlotLabels {
        let wide = |label: &str| self.fetch(label).encode_utf16().collect();
        SlotLabels {
            open: wide("GUI:Open"),
            easy_ai: wide("GUI:EasyAI"),
            medium_ai: wide("GUI:MediumAI"),
            brutal_ai: wide("GUI:HardAI"),
            closed: wide("GUI:Closed"),
        }
    }

    /// The values a combo box offers (`GadgetComboBoxSetItemData`).
    fn combo_values(&self, name: &str) -> Vec<i32> {
        self.options
            .as_ref()
            .and_then(|o| o.find(name).map(|i| o.state[i].item_data.clone()))
            .unwrap_or_default()
    }

    /// `SkirmishGameOptionsMenuInit`'s use of the preferences, from the
    /// file's text.
    pub fn apply_skirmish_preferences(&mut self, text: &str) {
        let prefs = Prefs::parse(text);
        let get = |key: &str| prefs.entries.get(key).map(String::as_str);
        // `getPreferredColor`: -1 (random) when missing or past the
        // colours. `getPreferredFaction`: random when missing, under
        // `PLAYERTEMPLATE_MIN` or a template without a starting building
        // (one the faction combo box does not offer).
        let num_colors = self.colour_names.len() as i32;
        let factions = self.combo_values("ComboBoxPlayerTemplate0");
        let colour = get("Color")
            .map(atoi)
            .filter(|c| (-1..num_colors).contains(c))
            .unwrap_or(-1);
        let faction = get("PlayerTemplate")
            .map(atoi)
            .filter(|&f| (super::PLAYERTEMPLATE_MIN..0).contains(&f) || factions.contains(&f))
            .unwrap_or(super::PLAYERTEMPLATE_RANDOM);
        let name = get("UserName")
            .map(|v| {
                super::lan_shell::quoted_printable_to_unicode(v)
                    .trim()
                    .to_owned()
            })
            .filter(|n| !n.is_empty())
            .or_else(crate::play::machine_name);
        if let Some(name) = &name {
            self.slots[0].name = name.encode_utf16().collect();
        }
        self.slots[0].state = SlotState::Player;
        self.slots[0].color = colour;
        self.slots[0].player_template = faction;
        // `ParseAsciiStringToGameInfo(TheSkirmishGameInfo, getSlotList())`.
        if let Some(list) = get("SlotList") {
            let limits = GameInfoLimits {
                num_colors,
                ..GameInfoLimits::default()
            };
            let labels = self.slot_labels();
            if let Some(game) = parse_ascii_string_to_game_info_with_labels(
                list.as_bytes(),
                limits,
                &GameInfoPaths::default(),
                &labels,
            ) {
                for (slot, parsed) in self.slots.iter_mut().zip(game.slots) {
                    let mut parsed = parsed;
                    if parsed.state == SlotState::Player {
                        // Our own slot keeps the preferences' name.
                        parsed.name.clone_from(&slot.name);
                    }
                    *slot = parsed;
                }
            }
        }
        // `getStartingCash`, `getSuperweaponRestricted`.
        if let Some(cash) = get("StartingCash").and_then(|v| v.trim().parse::<u32>().ok()) {
            if let Some(k) = self.cash.iter().position(|&c| c == cash) {
                self.cash_choice = k;
            }
        }
        if let Some(v) = get("SuperweaponRestrict") {
            self.superweapons_limited = v.eq_ignore_ascii_case("yes");
        }
        // `getPreferredMap`: a map the cache has, else the default.
        if let Some(map) = get("Map") {
            let map = iron_dunes_data::map_cache::quoted_printable_to_ascii(map.as_bytes());
            let map = String::from_utf8_lossy(&map).trim().to_owned();
            // Retail keeps a user map by its real path
            // (`<user data>\maps\<dir>\<leaf>.map`), the port by its
            // `UserData\Maps` one; `isValidMap(map, TRUE)` wants a
            // multiplayer map.
            let real = map.to_ascii_lowercase().replace('/', "\\");
            let user = "UserData".len();
            if let Some(k) = self.maps.iter().position(|m| {
                m.multiplayer
                    && (m.file.eq_ignore_ascii_case(&map)
                        || (!m.official
                            && m.file.len() > user
                            && real.ends_with(&m.file[user..].to_ascii_lowercase())))
            }) {
                self.map = k;
                self.map_before = k;
            }
        }
        // `max(15, min(61, getInt("FPS", m_framesPerSecondLimit)))`.
        let fps = get("FPS").map_or(self.default_fps, atoi);
        self.game_speed = fps.clamp(15, 61);
    }

    /// `SkirmishGameOptionsMenuInit`'s preferences, from `Skirmish.ini`.
    pub fn with_skirmish_preferences(mut self) -> Self {
        self.skirmish_prefs = true;
        if let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) {
            self.apply_skirmish_preferences(&text);
        }
        self
    }

    /// `SkirmishPreferences::write` over the file's other keys: the text.
    pub fn skirmish_preferences_text(&self, old: &str) -> String {
        let mut prefs = Prefs::parse(old);
        let mut set = |k: &str, v: String| {
            prefs.entries.insert(k.to_owned(), v);
        };
        let us = &self.slots[0];
        set("Color", us.color.to_string());
        set("PlayerTemplate", us.player_template.to_string());
        if let Some(map) = self.maps.get(self.map) {
            set("Map", map.file.clone());
        }
        set(
            "UserName",
            super::lan_shell::unicode_to_quoted_printable(&String::from_utf16_lossy(&us.name)),
        );
        let cash = self.cash.get(self.cash_choice).copied().unwrap_or(10000);
        set("StartingCash", cash.to_string());
        set(
            "SuperweaponRestrict",
            if self.superweapons_limited {
                "Yes"
            } else {
                "No"
            }
            .to_owned(),
        );
        if let Some(choice) = self.choice() {
            let game: &GameInfo = &choice.game.game_info;
            let list = iron_dunes_net::lan::game_info::game_info_to_ascii_string(game);
            set("SlotList", String::from_utf8_lossy(&list).into_owned());
        }
        set("FPS", self.game_speed.to_string());
        prefs.to_text()
    }

    /// `SkirmishPreferences prefs; prefs.write()`, as the skirmish menu's
    /// back and start buttons do.
    pub fn write_skirmish_preferences(&self) {
        if !self.skirmish_prefs
            || (self.screen != Screen::Options && self.screen != Screen::MapSelect)
        {
            return;
        }
        let Some(path) = path() else { return };
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let text = self.skirmish_preferences_text(&old);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::tests::setup;

    #[test]
    fn the_preferences_round_trip_through_the_files_text() {
        let mut s = setup();
        s.map = 2;
        s.slots[0].name = "Cole".encode_utf16().collect();
        s.slots[0].color = 1;
        s.slots[1].state = SlotState::BrutalAi;
        s.superweapons_limited = true;
        s.game_speed = 45;
        let text = s.skirmish_preferences_text("Other = kept\n");
        assert!(text.contains("Other = kept\n"), "{text}");
        assert!(text.contains("UserName = C_00o_00l_00e_00\n"), "{text}");
        assert!(text.contains("SuperweaponRestrict = Yes\n"), "{text}");
        assert!(text.contains("Map = maps\\tournament desert\\tournament desert.map\n"));
        let mut t = setup();
        t.apply_skirmish_preferences(&text);
        assert_eq!(t.map, 2);
        assert_eq!(String::from_utf16_lossy(&t.slots[0].name), "Cole");
        assert_eq!(t.slots[0].color, 1);
        assert_eq!(t.slots[1].state, SlotState::BrutalAi);
        assert!(t.superweapons_limited);
        assert_eq!(t.game_speed, 45);
    }

    #[test]
    fn bad_values_fall_back_as_the_getters_do() {
        let mut s = setup();
        s.apply_skirmish_preferences("Color = 9\nPlayerTemplate = 77\nFPS = 200\nMap = nowhere\n");
        assert_eq!(s.slots[0].color, -1);
        assert_eq!(
            s.slots[0].player_template,
            crate::setup::PLAYERTEMPLATE_RANDOM
        );
        assert_eq!(s.game_speed, 61);
        assert_eq!(s.map, 0);
    }

    #[test]
    fn atoi_reads_as_c_does() {
        assert_eq!(atoi(" -1"), -1);
        assert_eq!(atoi("30fps"), 30);
        assert_eq!(atoi("x"), 0);
    }
}
