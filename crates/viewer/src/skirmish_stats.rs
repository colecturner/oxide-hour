//! `SkirmishBattleHonors`: the skirmish record in `SkirmishStats.ini`
//! beside `Options.ini`, a `UserPreferences` file
//! (`SkirmishBattleHonors.cpp`).
//!
//! The score screen's `populatePlayerInfo` counts a skirmish's win or loss
//! and its streak, and on a win `updateSkirmishBattleHonors` adds the
//! honors the game earned and the map's endurance medals
//! (`<map>_<difficulty>`, the enemy computers beaten at that difficulty or
//! harder). `populateSkirmishBattleHonors` shows them in the skirmish
//! options' `ListboxInfo`, and the map list's stars are not drawn.

use crate::menus::Prefs;
use iron_dunes_formats::game_info::{GameInfo, SlotState};

/// `BattleHonors.h`'s bits of `Honors`.
pub const STREAK: i32 = 0x0000_0002;
pub const LOYALTY_USA: i32 = 0x0000_0020;
pub const LOYALTY_CHINA: i32 = 0x0000_0040;
pub const BATTLE_TANK: i32 = 0x0000_0080;
pub const AIR_WING: i32 = 0x0000_0100;
pub const LOYALTY_GLA: i32 = 0x0000_0200;
pub const CAMPAIGN_USA: i32 = 0x0000_0800;
pub const CAMPAIGN_CHINA: i32 = 0x0000_1000;
pub const CAMPAIGN_GLA: i32 = 0x0000_2000;
pub const BLITZ5: i32 = 0x0000_4000;
pub const BLITZ10: i32 = 0x0000_8000;
pub const APOCALYPSE: i32 = 0x0002_0000;

/// `SLOT_EASY_AI`, `SLOT_MED_AI`, `SLOT_BRUTAL_AI`.
pub const EASY: i32 = 2;
pub const MEDIUM: i32 = 3;
pub const BRUTAL: i32 = 4;

/// `MAX_GLOBAL_GENERAL_TYPES`.
const GENERALS: i32 = 9;

/// `LOGICFRAMES_PER_SECOND`.
const FRAMES_PER_SECOND: u32 = 30;

/// `SkirmishStats.ini` beside `Options.ini`.
fn path() -> Option<std::path::PathBuf> {
    Some(crate::menus::options_path()?.with_file_name("SkirmishStats.ini"))
}

/// C's `atoi`, as `UserPreferences::getInt` reads.
fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'-') => (-1i64, &s[1..]),
        Some(b'+') => (1, &s[1..]),
        _ => (1, s),
    };
    let mut value: i64 = 0;
    for b in digits.bytes().take_while(u8::is_ascii_digit) {
        value = (value * 10 + i64::from(b - b'0')).min(i64::from(u32::MAX) + 1);
    }
    (sign * value) as i32
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub prefs: Prefs,
}

impl Stats {
    /// `SkirmishBattleHonors()`: `load("SkirmishStats.ini")`, empty without
    /// one.
    pub fn load() -> Self {
        let text = path()
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        Self {
            prefs: Prefs::parse(&text),
        }
    }

    /// `UserPreferences::write`.
    pub fn write(&self) {
        let Some(path) = path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&path, self.prefs.to_text()) {
            eprintln!("cannot write {}: {e}", path.display());
        }
    }

    /// `getInt(key, 0)`.
    fn int(&self, key: &str) -> i32 {
        self.prefs.entries.get(key).map_or(0, |v| atoi(v))
    }

    fn set_int(&mut self, key: &str, value: i32) {
        self.prefs.entries.insert(key.to_owned(), value.to_string());
    }

    pub fn wins(&self) -> i32 {
        self.int("Wins")
    }
    pub fn losses(&self) -> i32 {
        self.int("Losses")
    }
    pub fn win_streak(&self) -> i32 {
        self.int("WinStreak")
    }
    pub fn best_win_streak(&self) -> i32 {
        self.int("BestWinStreak")
    }
    pub fn honors(&self) -> i32 {
        self.int("Honors")
    }

    /// `setHonors`: or'd into the stored bits.
    fn set_honors(&mut self, which: i32) {
        let honors = self.honors();
        self.set_int("Honors", honors | which);
    }

    /// `getEnduranceMedal`: `"%s_%d"` of the map and the difficulty.
    pub fn endurance(&self, map: &str, difficulty: i32) -> i32 {
        self.int(&format!("{map}_{difficulty}"))
    }

    fn set_endurance(&mut self, map: &str, difficulty: i32, beaten: i32) {
        self.set_int(&format!("{map}_{difficulty}"), beaten);
    }

    /// `get<side>CampaignComplete`: `<side>Campaign_<difficulty>`
    /// (`DIFFICULTY_EASY` 0 to `DIFFICULTY_HARD` 2).
    fn campaign(&self, side: &str, difficulty: i32) -> bool {
        self.int(&format!("{side}Campaign_{difficulty}")) != 0
    }

    /// `getChallengeCampaignComplete` of any general.
    fn challenge(&self, difficulty: i32) -> bool {
        (0..GENERALS).any(|g| self.int(&format!("ChallengeCampaign{g}_{difficulty}")) != 0)
    }

    /// `populatePlayerInfo`'s skirmish record and, on a win,
    /// `updateSkirmishBattleHonors`, for the local player (`side`, its
    /// template's side) after `frame` logic frames. The superweapon,
    /// vehicle and aircraft honors want the score keeper's counts by
    /// template and kind, which the shell does not have: they are left as
    /// stored.
    pub fn record(&mut self, game: &GameInfo, local: usize, victory: bool, frame: u32, side: &str) {
        if victory {
            self.set_int("Wins", self.wins() + 1);
            self.set_int("WinStreak", self.win_streak() + 1);
            self.set_int(
                "BestWinStreak",
                self.best_win_streak().max(self.win_streak()),
            );
            self.update_honors(game, local, frame, side);
        } else {
            self.set_int("Losses", self.losses() + 1);
            self.set_int("WinStreak", 0);
        }
        // `setLastGeneral`, `setNumGamesLoyal`.
        let last = self.prefs.entries.get("LastHouse").cloned();
        self.prefs
            .entries
            .insert("LastHouse".to_owned(), side.to_owned());
        if last.as_deref() != Some(side) {
            self.set_int("LoyalGames", 0);
        } else {
            self.set_int("LoyalGames", self.int("LoyalGames") + 1);
        }
    }

    /// `updateSkirmishBattleHonors`.
    fn update_honors(&mut self, game: &GameInfo, local: usize, frame: u32, side: &str) {
        if self.win_streak() >= 5 {
            self.set_honors(STREAK);
        }
        let minutes = frame / FRAMES_PER_SECOND / 60;
        if minutes < 5 {
            self.set_honors(BLITZ5);
        }
        if minutes < 10 {
            self.set_honors(BLITZ10);
        }
        let loyal = self.int("LoyalGames") >= 20;
        for (s, bit) in [
            ("America", LOYALTY_USA),
            ("China", LOYALTY_CHINA),
            ("GLA", LOYALTY_GLA),
        ] {
            if loyal && side == s {
                self.set_honors(bit);
            }
        }
        // The endurance medals: the enemy computers at each difficulty
        // (`isSlotLocalAlly`: the local slot, or a team shared with it).
        let local_team = game.slots.get(local).map(|s| s.team_number);
        let ally = |i: usize, team: i32| {
            i == local || local_team.is_none() || (team >= 0 && Some(team) == local_team)
        };
        let (mut easy, mut medium, mut brutal) = (0, 0, 0);
        for (i, slot) in game.slots.iter().enumerate() {
            if !slot.is_ai() || ally(i, slot.team_number) {
                continue;
            }
            match slot.state {
                SlotState::EasyAi => easy += 1,
                SlotState::MedAi => medium += 1,
                SlotState::BrutalAi => brutal += 1,
                _ => {}
            }
        }
        if easy + medium + brutal == 0 {
            return;
        }
        let map = String::from_utf8_lossy(&game.map).into_owned();
        let old = [EASY, MEDIUM, BRUTAL].map(|d| self.endurance(&map, d));
        if easy > 0 {
            self.set_endurance(&map, EASY, old[0].max(easy + medium + brutal));
        }
        if medium > 0 {
            self.set_endurance(&map, MEDIUM, old[1].max(medium + brutal));
        }
        if brutal > 0 {
            self.set_endurance(&map, BRUTAL, old[2].max(brutal));
        }
    }

    /// `populateSkirmishBattleHonors`' two rows of six: each honor's image
    /// and whether it is earned (else drawn grey). `maps` is the map cache's
    /// official multiplayer maps and their player counts, for the
    /// endurance and ultimate medals.
    pub fn honor_cells(&self, maps: &[(String, i32)]) -> [[(&'static str, bool); 6]; 2] {
        let honors = self.honors();
        let campaign = |side: &str, names: [&'static str; 3], bit: i32| {
            if self.campaign(side, 2) {
                (names[2], true)
            } else if self.campaign(side, 1) {
                (names[1], true)
            } else if self.campaign(side, 0) {
                (names[0], true)
            } else {
                (names[0], honors & bit != 0)
            }
        };
        let challenge = if self.challenge(2) {
            ("Challenge_Gold", true)
        } else if self.challenge(1) {
            ("Challenge_Silver", true)
        } else if self.challenge(0) {
            ("Challenge_Bronz", true)
        } else {
            ("Challenge_Bronz", false)
        };
        let (mut missing_easy, mut missing_medium, mut missing_brutal) = (false, false, false);
        for (map, _) in maps {
            let easy = self.endurance(map, EASY) != 0;
            let med = self.endurance(map, MEDIUM) != 0;
            let hard = self.endurance(map, BRUTAL) != 0;
            missing_easy |= !easy && !med && !hard;
            missing_medium |= !med && !hard;
            missing_brutal |= !hard;
        }
        let endurance = if !missing_brutal {
            ("Endurance_G", true)
        } else if !missing_medium {
            ("Endurance_S", true)
        } else if !missing_easy {
            ("Endurance_B", true)
        } else {
            ("Endurance_B", false)
        };
        let blitz = if honors & BLITZ5 != 0 {
            ("HonorBlitz5", true)
        } else if honors & BLITZ10 != 0 {
            ("HonorBlitz10", true)
        } else {
            ("HonorBlitz10", false)
        };
        let streak = match self.best_win_streak() {
            s if s >= 1000 => ("HonorStreak_1000", true),
            s if s >= 500 => ("HonorStreak_500", true),
            s if s >= 100 => ("HonorStreak_100", true),
            s if s >= 25 => ("HonorStreak_G", true),
            s if s >= 10 => ("HonorStreak_S", true),
            s if s >= 3 => ("HonorStreak_B", true),
            _ => ("HonorStreak_B", false),
        };
        let domination = match self.wins() {
            w if w >= 10000 => ("Domination_10000", true),
            w if w >= 1000 => ("Domination_1000", true),
            w if w >= 500 => ("Domination_500", true),
            w if w >= 100 => ("Domination_100", true),
            _ => ("Domination_100", false),
        };
        // `perfect`: every map's brutal medal for all its opponents.
        let ultimate = maps
            .iter()
            .all(|(map, players)| self.endurance(map, BRUTAL) >= players - 1);
        [
            [
                campaign(
                    "CHINA",
                    ["ChinaCampaign_B", "ChinaCampaign_S", "ChinaCampaign_G"],
                    CAMPAIGN_CHINA,
                ),
                campaign(
                    "GLA",
                    ["GLACampaign_B", "GLACampaign_S", "GLACampaign_G"],
                    CAMPAIGN_GLA,
                ),
                campaign(
                    "USA",
                    ["USACampaign_B", "USACampaign_S", "USACampaign_G"],
                    CAMPAIGN_USA,
                ),
                challenge,
                ("HonorAirWing", honors & AIR_WING != 0),
                ("HonorBattleTank", honors & BATTLE_TANK != 0),
            ],
            [
                endurance,
                ("Apocalypse", honors & APOCALYPSE != 0),
                blitz,
                streak,
                domination,
                ("Ultimate", ultimate),
            ],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_win_counts_its_streak_blitz_and_endurance_medals_in_retail_s_keys() {
        let mut stats = Stats {
            prefs: Prefs::parse("Wins = 2\nWinStreak = 4\nBestWinStreak = 4\nLastHouse = China\n"),
        };
        let mut game = GameInfo {
            map: b"maps\\tournament desert\\tournament desert.map".to_vec(),
            ..GameInfo::default()
        };
        for (i, state) in [
            (0, SlotState::Player),
            (1, SlotState::BrutalAi),
            (2, SlotState::EasyAi),
        ] {
            game.slots[i].state = state;
            game.slots[i].team_number = -1;
        }
        stats.record(&game, 0, true, 30 * 60 * 7, "China");
        let text = stats.prefs.to_text();
        assert!(text.contains("Wins = 3\n"));
        assert!(text.contains("WinStreak = 5\n"));
        assert!(text.contains("BestWinStreak = 5\n"));
        assert!(text.contains("LoyalGames = 1\n"));
        // Streak and Blitz10, not Blitz5 after 7 minutes.
        assert_eq!(stats.honors(), STREAK | BLITZ10);
        let map = "maps\\tournament desert\\tournament desert.map";
        assert!(text.contains(&format!("{map}_2 = 2\n")));
        assert!(text.contains(&format!("{map}_4 = 1\n")));
        assert!(!text.contains(&format!("{map}_3 =")));
        let cells = stats.honor_cells(&[(map.to_owned(), 4)]);
        assert_eq!(cells[1][0], ("Endurance_G", true));
        assert_eq!(cells[1][3], ("HonorStreak_B", true));
        assert_eq!(cells[1][5], ("Ultimate", false));
        // A loss ends the streak and keeps the best.
        stats.record(&game, 0, false, 100, "GLA");
        assert_eq!(stats.win_streak(), 0);
        assert_eq!(stats.best_win_streak(), 5);
        assert_eq!(stats.losses(), 1);
        assert!(stats.prefs.to_text().contains("LoyalGames = 0\n"));
    }
}
