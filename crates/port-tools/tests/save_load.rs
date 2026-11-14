// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A save made mid-game loads and goes on as the game it was made from: a
//! skirmish that a bot plays up to the save, then left to the computer, has
//! the same logic CRC every frame whether it ran on or was saved, written,
//! read back and resumed.

use iron_dunes_formats::save_game::{MapDirectories, SaveGameInfo};
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_tools::bot::{Bot, BotConfig};
use iron_dunes_tools::headless::{
    run_skirmish, InstallPaths, LiveFrame, ScenarioOptions, SkirmishOptions,
};
use iron_dunes_tools::save_game::{save_bytes, Journal, Resume, SaveGame};
use std::io;
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

fn crc(list: &ObjectList, ctx: &NewObjectContext<'_>) -> u32 {
    iron_dunes_logic::logic_crc::logic_crc(
        list,
        ctx.weapons,
        ctx.random,
        ctx.players,
        ctx.ai_data,
        &[],
        &mut |crc| iron_dunes_logic::ai_crc::crc_ai_groups(&list.ai_groups, crc),
    )
}

/// The frame the save is made before, and the frames run in all.
const SAVE: u32 = 3000;
const FRAMES: u32 = 4500;

fn options() -> SkirmishOptions {
    SkirmishOptions {
        scenario: ScenarioOptions {
            map: Some("Tournament Desert".to_owned()),
            seed: 7,
            start_frame: 0,
            frames: FRAMES,
        },
        ..SkirmishOptions::default()
    }
}

fn save_of(frame: &LiveFrame<'_, '_>, journal: &Journal) -> io::Result<Vec<u8>> {
    let mut partition = frame.list.partition.clone();
    let mut save = SaveGame {
        info: SaveGameInfo {
            description: "mid-game".encode_utf16().collect(),
            mission_number: -1,
            ..SaveGameInfo::default()
        },
        partition: save_bytes(&mut partition)?,
        journal: journal.clone(),
        ..SaveGame::default()
    };
    save.journal.frame = frame.ctx.frame;
    save.map.high_object_id = frame.list.next_id;
    save.map.pristine_map_name = frame.map_name.to_vec();
    save.map.embedded_map = frame.map_file.to_vec();
    save.write()
}

#[test]
fn a_mid_game_save_resumes_with_the_same_crcs() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };

    // The game run on, saved on the way.
    let mut bot = Bot::new(BotConfig::for_difficulty(1));
    let mut journal = Journal {
        start: b"Tournament Desert, seed 7".to_vec(),
        ..Journal::default()
    };
    let mut file = None;
    let mut straight = Vec::new();
    run_skirmish(&paths, &options(), |frame| {
        let at = frame.ctx.frame;
        if at == SAVE {
            file = Some(save_of(frame, &journal)?);
        }
        if at >= FRAMES {
            return Ok(false);
        }
        straight.push((at, crc(frame.list, frame.ctx)));
        if at < SAVE {
            bot.think(frame)?;
            journal.record(at, frame.commands);
        }
        Ok(true)
    })?;
    let file = file.expect("the save was made");
    assert!(
        journal.commands.len() >= 20,
        "the bot gave {} commands",
        journal.commands.len()
    );

    // The save read back and resumed.
    let save = SaveGame::read(&file, MapDirectories::default())?;
    assert_eq!(save.journal.frame, SAVE);
    assert!(save.map.embedded_map.len() > 1000);
    let mut resume = Resume::new(save.journal.clone());
    let mut resumed = Vec::new();
    run_skirmish(&paths, &options(), |frame| {
        let at = frame.ctx.frame;
        if at == SAVE {
            save.verify(frame.list)?;
            assert_eq!(save.map.high_object_id, frame.list.next_id);
        }
        if at >= FRAMES {
            return Ok(false);
        }
        resumed.push((at, crc(frame.list, frame.ctx)));
        if resume.replaying(at) {
            resume.append(at, frame.commands)?;
        }
        Ok(true)
    })?;

    assert_eq!(straight.len(), resumed.len());
    let first = straight
        .iter()
        .zip(&resumed)
        .find(|(a, b)| a != b)
        .map(|(a, b)| (a.0, a.1, b.1));
    assert_eq!(first, None, "the first frame whose CRC differs");
    Ok(())
}
