// Based on EA's GameState.cpp (saveGame, loadGame), GameStateMap.cpp and
// PopupSaveLoad.cpp's setEditDescription.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A game's save and load: what the window's game started from (written
//! as the save's start block, [`GameStart`]), the save made from the logic
//! frame the game is paused on, and the load's start of the same game,
//! its logic then loaded from the save.
use iron_dunes_core::xfer::{Snapshot, Xfer, XferLoad, XferMode, XferVersion};
use iron_dunes_formats::game_info::{GameInfo, GameSlot, SlotState};
use iron_dunes_formats::save_game::{
    GameStateMap, MapDirectories, SaveDate, SaveGameInfo, SkirmishGameInfo, SkirmishSlot,
    GAME_SINGLE_PLAYER, GAME_SKIRMISH, SAVE_FILE_TYPE_NORMAL,
};
use iron_dunes_tools::headless::{CampaignGame, GameSetup, LiveFrame, SkirmishGame};
use iron_dunes_tools::save_game::{
    logic_blocks, save_bytes, CampaignBlock, SaveGame, TacticalView,
};
use std::io::{self, Cursor};

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// What a game was started from: a single player mission, the shell's
/// skirmish, or the command line's.
#[derive(Debug, Clone, PartialEq)]
pub enum GameStart {
    Campaign(CampaignGame),
    Skirmish(Box<SkirmishGame>),
    Command(CommandGame),
}

/// The command line's skirmish.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandGame {
    pub map: Option<String>,
    pub faction: String,
    pub ai_faction: String,
    pub difficulty: i32,
    pub seed: u32,
    pub opponents: usize,
    pub setup: GameSetup,
}

fn xfer_bytes(xfer: &mut dyn Xfer, bytes: &mut Vec<u8>) -> io::Result<()> {
    let mut len = bytes.len() as u32;
    xfer.xfer_unsigned_int(&mut len)?;
    bytes.resize(len as usize, 0);
    xfer.xfer_user(bytes)
}

fn xfer_string(xfer: &mut dyn Xfer, s: &mut String) -> io::Result<()> {
    let mut bytes = s.as_bytes().to_vec();
    xfer_bytes(xfer, &mut bytes)?;
    *s = String::from_utf8(bytes).map_err(|_| invalid("a start's text is not UTF-8"))?;
    Ok(())
}

fn xfer_usize(xfer: &mut dyn Xfer, v: &mut usize) -> io::Result<()> {
    let mut n = *v as u32;
    xfer.xfer_unsigned_int(&mut n)?;
    *v = n as usize;
    Ok(())
}

fn xfer_option_usize(xfer: &mut dyn Xfer, v: &mut Option<usize>) -> io::Result<()> {
    let mut n = v.map_or(-1, |v| v as i32);
    xfer.xfer_int(&mut n)?;
    *v = usize::try_from(n).ok();
    Ok(())
}

const SLOT_STATES: [SlotState; 6] = [
    SlotState::Open,
    SlotState::Closed,
    SlotState::EasyAi,
    SlotState::MedAi,
    SlotState::BrutalAi,
    SlotState::Player,
];

fn slot_state_number(state: SlotState) -> i32 {
    SLOT_STATES.iter().position(|&s| s == state).unwrap_or(1) as i32
}

fn xfer_slot(xfer: &mut dyn Xfer, slot: &mut GameSlot) -> io::Result<()> {
    let mut state = slot_state_number(slot.state);
    xfer.xfer_int(&mut state)?;
    slot.state = *usize::try_from(state)
        .ok()
        .and_then(|s| SLOT_STATES.get(s))
        .ok_or_else(|| invalid("an unknown slot state"))?;
    xfer.xfer_bool(&mut slot.is_accepted)?;
    xfer.xfer_bool(&mut slot.has_map)?;
    xfer.xfer_bool(&mut slot.is_muted)?;
    for v in [
        &mut slot.color,
        &mut slot.start_pos,
        &mut slot.player_template,
        &mut slot.team_number,
        &mut slot.orig_color,
        &mut slot.orig_start_pos,
        &mut slot.orig_player_template,
    ] {
        xfer.xfer_int(v)?;
    }
    xfer.xfer_unicode_string(&mut slot.name)
}

fn xfer_game_info(xfer: &mut dyn Xfer, g: &mut GameInfo) -> io::Result<()> {
    for slot in &mut g.slots {
        xfer_slot(xfer, slot)?;
    }
    xfer_bytes(xfer, &mut g.map)?;
    xfer.xfer_unsigned_int(&mut g.map_crc)?;
    xfer.xfer_unsigned_int(&mut g.map_size)?;
    xfer.xfer_int(&mut g.map_contents_mask)?;
    xfer.xfer_int(&mut g.seed)?;
    xfer.xfer_int(&mut g.crc_interval)?;
    xfer.xfer_int(&mut g.use_stats)?;
    xfer.xfer_unsigned_short(&mut g.superweapon_restriction)?;
    xfer.xfer_unsigned_int(&mut g.starting_cash)?;
    xfer.xfer_bool(&mut g.old_factions_only)
}

impl GameStart {
    /// Version 1: the kind, then its fields.
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current: XferVersion = 1;
        let mut version = current;
        xfer.xfer_version(&mut version, current)?;
        let mut kind: u8 = match self {
            Self::Campaign(_) => 0,
            Self::Skirmish(_) => 1,
            Self::Command(_) => 2,
        };
        xfer.xfer_unsigned_byte(&mut kind)?;
        if xfer.mode() == XferMode::Load {
            *self = match kind {
                0 => Self::Campaign(CampaignGame {
                    campaign: Vec::new(),
                    mission: 0,
                    difficulty: 0,
                    rank_points: 0,
                    general: None,
                }),
                1 => Self::Skirmish(Box::new(SkirmishGame {
                    game_info: GameInfo::default(),
                    local_slot: 0,
                })),
                2 => Self::Command(CommandGame::default()),
                _ => return Err(invalid(format!("an unknown game start {kind}"))),
            };
        }
        match self {
            Self::Campaign(c) => {
                xfer_bytes(xfer, &mut c.campaign)?;
                xfer_usize(xfer, &mut c.mission)?;
                xfer.xfer_int(&mut c.difficulty)?;
                xfer.xfer_int(&mut c.rank_points)?;
                xfer_option_usize(xfer, &mut c.general)
            }
            Self::Skirmish(s) => {
                xfer_game_info(xfer, &mut s.game_info)?;
                xfer_usize(xfer, &mut s.local_slot)
            }
            Self::Command(c) => {
                let mut map = c.map.clone().unwrap_or_default();
                xfer_string(xfer, &mut map)?;
                c.map = (!map.is_empty()).then_some(map);
                xfer_string(xfer, &mut c.faction)?;
                xfer_string(xfer, &mut c.ai_faction)?;
                xfer.xfer_int(&mut c.difficulty)?;
                xfer.xfer_unsigned_int(&mut c.seed)?;
                xfer_usize(xfer, &mut c.opponents)?;
                for colour in &mut c.setup.colors {
                    xfer_option_usize(xfer, colour)?;
                }
                let mut cash = c.setup.starting_cash.map_or(-1, |c| c as i64);
                xfer.xfer_int64(&mut cash)?;
                c.setup.starting_cash = u32::try_from(cash).ok();
                Ok(())
            }
        }
    }

    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        save_bytes(&mut self.clone())
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        let mut start = Self::Command(CommandGame::default());
        let mut xfer = XferLoad::new(Cursor::new(bytes));
        start.xfer(&mut xfer)?;
        Ok(start)
    }
}

impl Snapshot for GameStart {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        GameStart::xfer(self, xfer)
    }
}

/// `GameSlot`'s `SkirmishGameInfo` record, as `GameInfo::xfer` writes it.
fn skirmish_info(game: &GameInfo) -> SkirmishGameInfo {
    let mut info = SkirmishGameInfo::new(MapDirectories::default(), game.starting_cash);
    for (to, from) in info.slots.iter_mut().zip(&game.slots) {
        *to = SkirmishSlot {
            state: slot_state_number(from.state),
            name: from.name.clone(),
            accepted: from.is_accepted,
            muted: from.is_muted,
            color: from.color,
            start_pos: from.start_pos,
            player_template: from.player_template,
            team_number: from.team_number,
            original_color: from.orig_color,
            original_start_pos: from.orig_start_pos,
            original_player_template: from.orig_player_template,
        };
    }
    info.crc_interval = game.crc_interval;
    info.in_game = true;
    info.in_progress = true;
    info.map_name = game.map.clone();
    info.map_crc = game.map_crc;
    info.map_size = game.map_size;
    info.map_mask = game.map_contents_mask;
    info.seed = game.seed;
    info.superweapon_restriction = game.superweapon_restriction;
    info
}

/// `GetLocalTime`, as the UTC clock gives it (the port has no time zone
/// database).
pub fn now() -> SaveDate {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_millis());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    SaveDate {
        year: year as u16,
        month: month as u16,
        day: day as u16,
        // 1970-01-01 was a Thursday.
        day_of_week: (days + 4).rem_euclid(7) as u16,
        hour: (rem / 3600) as u16,
        minute: (rem / 60 % 60) as u16,
        second: (rem % 60) as u16,
        milliseconds: millis as u16,
    }
}

/// What a save needs of the game besides the logic.
pub struct SaveContext<'a> {
    pub start: &'a GameStart,
    /// The map's name and its file's bytes.
    pub map_name: &'a [u8],
    pub map_bytes: &'a [u8],
    /// The campaign's name and the mission's.
    pub campaign: Option<(&'a [u8], &'a [u8])>,
}

/// `GameState::saveGame`: the blocks from the frame the game is paused
/// before, the camera standing as `view` says.
pub fn make_save(
    frame: &mut LiveFrame<'_, '_>,
    context: &SaveContext<'_>,
    view: Option<TacticalView>,
    description: &str,
) -> io::Result<SaveGame> {
    let leaf = context
        .map_name
        .rsplit(|&b| b == b'\\')
        .nth(1)
        .unwrap_or(context.map_name)
        .to_vec();
    let mut save = SaveGame {
        info: SaveGameInfo {
            map_label: leaf,
            date: now(),
            mission_number: -1,
            description: description.encode_utf16().collect(),
            save_file_type: SAVE_FILE_TYPE_NORMAL,
            ..SaveGameInfo::default()
        },
        map: GameStateMap {
            save_game_map_name: context.map_name.to_vec(),
            pristine_map_name: context.map_name.to_vec(),
            embedded_map: context.map_bytes.to_vec(),
            high_object_id: frame.list.next_id,
            ..GameStateMap::default()
        },
        view,
        start: context.start.to_bytes()?,
        ..SaveGame::default()
    };
    match context.start {
        GameStart::Campaign(c) => {
            let (campaign, mission) = context.campaign.unwrap_or((&c.campaign, b""));
            save.info.campaign_side = campaign.to_vec();
            save.info.mission_number = c.mission as i32;
            save.map.game_mode = GAME_SINGLE_PLAYER;
            save.campaign = CampaignBlock {
                campaign: campaign.to_vec(),
                mission: mission.to_vec(),
                rank_points: c.rank_points,
                difficulty: c.difficulty,
                challenge: None,
                player_template: c.general.map_or(-1, |g| g as i32),
            };
        }
        GameStart::Skirmish(s) => {
            save.map.game_mode = GAME_SKIRMISH;
            save.map.skirmish_game_info = Some(skirmish_info(&s.game_info));
        }
        GameStart::Command(_) => save.map.game_mode = GAME_SKIRMISH,
    }
    save.logic = logic_blocks(frame, &save.campaign)?;
    Ok(save)
}

/// `GameState::loadGame`'s start: the game the save began, for its logic
/// blocks to load into (or, for an older save, for its journal to run to
/// the saved frame).
pub fn load(path: &std::path::Path) -> io::Result<(GameStart, SaveGame)> {
    let bytes = std::fs::read(path)?;
    let save = SaveGame::read(&bytes, MapDirectories::default())?;
    let start = GameStart::from_bytes(&save.start)?;
    Ok((start, save))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_start_reads_back() {
        let mut info = GameInfo::default();
        info.slots[0].state = SlotState::Player;
        info.slots[0].name = "Me".encode_utf16().collect();
        info.slots[1].state = SlotState::BrutalAi;
        info.slots[1].team_number = 1;
        info.map = b"maps\\tournament desert\\tournament desert.map".to_vec();
        info.seed = 42;
        info.starting_cash = 10_000;
        let starts = [
            GameStart::Campaign(CampaignGame {
                campaign: b"usa".to_vec(),
                mission: 2,
                difficulty: 1,
                rank_points: 5,
                general: Some(3),
            }),
            GameStart::Skirmish(Box::new(SkirmishGame {
                game_info: info,
                local_slot: 0,
            })),
            GameStart::Command(CommandGame {
                map: Some("Tournament Desert".into()),
                faction: "America".into(),
                ai_faction: "China".into(),
                difficulty: 2,
                seed: 9,
                opponents: 1,
                setup: GameSetup {
                    colors: [Some(2), None],
                    starting_cash: Some(5000),
                },
            }),
        ];
        for start in starts {
            let bytes = start.to_bytes().unwrap();
            assert_eq!(GameStart::from_bytes(&bytes).unwrap(), start);
        }
    }

    #[test]
    fn the_clock_reads_as_a_date() {
        let d = now();
        assert!(d.year >= 2026 && (1..=12).contains(&d.month) && (1..=31).contains(&d.day));
        assert!(d.hour < 24 && d.minute < 60 && d.day_of_week < 7);
    }
}
