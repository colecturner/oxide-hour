// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A save made mid-game loads and goes on as the game it was made from.
//! The save is a `.sav` file as the window writes it: retail's blocks with
//! the logic's snapshot among them. A fresh game of the same start loads it
//! at its first frame and then has the same logic CRC every frame as the
//! game that saved ran on with: a skirmish a bot plays on both sides of the
//! save, and a campaign mission. An older save holding a command journal
//! still resumes by running the journal to its frame.

use oxide_hour_formats::save_game::{MapDirectories, SaveGameInfo};
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_tools::bot::{Bot, BotConfig};
use oxide_hour_tools::headless::{
    run_campaign_game, run_skirmish, CampaignGame, InstallPaths, LiveFrame, ScenarioOptions,
    SkirmishOptions,
};
use oxide_hour_tools::save_game::{
    blocks, load_logic, logic_blocks, save_bytes, CampaignBlock, Journal, Resume, SaveGame,
    TacticalView, JOURNAL_BLOCK, PARTITION_BLOCK_STRING, START_BLOCK,
};
use std::io;
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

fn crc(list: &ObjectList, ctx: &NewObjectContext<'_>) -> u32 {
    oxide_hour_logic::logic_crc::logic_crc(
        list,
        ctx.weapons,
        ctx.random,
        ctx.players,
        ctx.ai_data,
        &[],
        &mut |crc| oxide_hour_logic::ai_crc::crc_ai_groups(&list.ai_groups, crc),
    )
}

/// The frame the save is made before, and the frames run in all.
const SAVE: u32 = 3000;
const FRAMES: u32 = SAVE + 3100;

fn options(frames: u32) -> SkirmishOptions {
    SkirmishOptions {
        scenario: ScenarioOptions {
            map: Some("Tournament Desert".to_owned()),
            seed: 7,
            start_frame: 0,
            frames,
        },
        ..SkirmishOptions::default()
    }
}

/// The window's save: retail's blocks, the logic's among them, and the
/// start.
fn save_of(frame: &mut LiveFrame<'_, '_>, campaign: CampaignBlock) -> io::Result<Vec<u8>> {
    let mut save = SaveGame {
        info: SaveGameInfo {
            description: "mid-game".encode_utf16().collect(),
            mission_number: -1,
            ..SaveGameInfo::default()
        },
        campaign,
        view: Some(TacticalView {
            angle: 0.25,
            position: [100.0, 200.0, 10.0],
        }),
        start: b"the test's game".to_vec(),
        ..SaveGame::default()
    };
    save.map.high_object_id = frame.list.next_id;
    save.map.pristine_map_name = frame.map_name.to_vec();
    save.map.embedded_map = frame.map_file.to_vec();
    save.logic = logic_blocks(frame, &save.campaign)?;
    save.write()
}

/// The first frame whose CRC differs: the frame and each run's CRC.
fn first_difference(a: &[(u32, u32)], b: &[(u32, u32)]) -> Option<(u32, u32, u32)> {
    a.iter()
        .zip(b)
        .find(|(x, y)| x != y)
        .map(|(x, y)| (x.0, x.1, y.1))
}

/// The file's blocks in retail's registration order, the port's slab just
/// before `CHUNK_TeamFactory` and its start last.
fn check_layout(file: &[u8]) -> io::Result<SaveGame> {
    let names: Vec<Vec<u8>> = blocks(file)?.into_iter().map(|(n, _)| n).collect();
    let names: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
    assert_eq!(
        names,
        [
            &b"CHUNK_GameState"[..],
            b"CHUNK_Campaign",
            b"CHUNK_GameStateMap",
            b"CHUNK_IronDunesSlab",
            b"CHUNK_TeamFactory",
            b"CHUNK_Players",
            b"CHUNK_GameLogic",
            b"CHUNK_ScriptEngine",
            b"CHUNK_SidesList",
            b"CHUNK_TacticalView",
            PARTITION_BLOCK_STRING,
            b"CHUNK_IronDunesObjects",
            b"CHUNK_IronDunesLogic",
            b"CHUNK_IronDunesPlayers",
            b"CHUNK_IronDunesScripts",
            b"CHUNK_IronDunesWorld",
            START_BLOCK,
        ]
    );
    let save = SaveGame::read(file, MapDirectories::default())?;
    assert!(save.journal.is_none());
    assert_eq!(save.start, b"the test's game");
    assert_eq!(save.view.map(|v| v.angle), Some(0.25));
    assert!(save.map.embedded_map.len() > 1000);
    Ok(save)
}

/// A skirmish a bot plays through the save: a fresh game loads the save
/// and the bot goes on from its state at the save.
#[test]
fn a_skirmish_save_loads_into_a_fresh_game() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let mut bot = Bot::new(BotConfig::for_difficulty(1));
    let mut saved = None;
    let mut straight = Vec::new();
    run_skirmish(&paths, &options(FRAMES), |frame| {
        let at = frame.ctx.frame;
        if at == SAVE {
            saved = Some((save_of(frame, CampaignBlock::default())?, bot.clone()));
        }
        if at >= FRAMES {
            return Ok(false);
        }
        if at >= SAVE {
            straight.push((at, crc(frame.list, frame.ctx)));
        }
        bot.think(frame)?;
        Ok(true)
    })?;
    let (file, saved_bot) = saved.expect("the save was made");
    let save = check_layout(&file)?;

    // At the fresh game's first frame, as the window loads; and into a
    // game run short of the save, whose terrain lacks what the structures
    // built since lowered.
    for load_at in [0, SAVE - 500] {
        let mut bot = None;
        let mut loaded = Vec::new();
        run_skirmish(&paths, &options(FRAMES), |frame| {
            if bot.is_none() && frame.ctx.frame == load_at {
                let report = load_logic(frame, &save)?;
                assert!(report.skipped.is_empty(), "{:?}", report.skipped);
                assert_eq!(frame.ctx.frame, SAVE);
                assert_eq!(save.map.high_object_id, frame.list.next_id);
                bot = Some(saved_bot.clone());
            }
            let at = frame.ctx.frame;
            if at >= FRAMES {
                return Ok(false);
            }
            let Some(b) = bot.as_mut() else {
                return Ok(true);
            };
            loaded.push((at, crc(frame.list, frame.ctx)));
            b.think(frame)?;
            Ok(true)
        })?;
        assert_eq!(straight.len() as u32, FRAMES - SAVE);
        assert_eq!(straight.len(), loaded.len());
        assert_eq!(
            first_difference(&straight, &loaded),
            None,
            "loaded at frame {load_at}"
        );
    }
    Ok(())
}

/// A campaign mission saved mid-mission, loaded into the same mission
/// started again.
#[test]
fn a_campaign_save_loads_into_the_mission_started_again() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let game = CampaignGame {
        campaign: b"GLA".to_vec(),
        mission: 0,
        difficulty: 1,
        rank_points: 0,
        general: None,
    };
    let campaign = CampaignBlock {
        campaign: b"GLA".to_vec(),
        mission: b"Mission01".to_vec(),
        rank_points: 0,
        difficulty: 1,
        challenge: None,
        player_template: -1,
    };
    let mut file = None;
    let mut straight = Vec::new();
    let summary = run_campaign_game(&paths, &game, |frame| {
        let at = frame.ctx.frame;
        if at == SAVE {
            file = Some(save_of(frame, campaign.clone())?);
        }
        if at >= FRAMES {
            return Ok(false);
        }
        if at >= SAVE {
            straight.push((at, crc(frame.list, frame.ctx)));
        }
        Ok(true)
    })?;
    assert_eq!(summary.stop.map(|(f, e)| format!("{f}: {e}")), None);
    let save = check_layout(&file.expect("the save was made"))?;
    assert_eq!(save.campaign, campaign);

    let mut done = false;
    let mut loaded = Vec::new();
    let summary = run_campaign_game(&paths, &game, |frame| {
        if !done {
            let report = load_logic(frame, &save)?;
            assert!(report.skipped.is_empty(), "{:?}", report.skipped);
            assert_eq!(frame.ctx.frame, SAVE);
            done = true;
        }
        let at = frame.ctx.frame;
        if at >= FRAMES {
            return Ok(false);
        }
        loaded.push((at, crc(frame.list, frame.ctx)));
        Ok(true)
    })?;
    assert_eq!(summary.stop.map(|(f, e)| format!("{f}: {e}")), None);
    assert_eq!(straight.len() as u32, FRAMES - SAVE);
    assert_eq!(straight.len(), loaded.len());
    assert_eq!(first_difference(&straight, &loaded), None);
    Ok(())
}

/// An older save: retail's blocks, the partition manager's and the
/// command journal, resumed by running the journal to the saved frame.
#[test]
fn an_older_journal_save_still_resumes() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    const OLD_FRAMES: u32 = 4500;
    let mut bot = Bot::new(BotConfig::for_difficulty(1));
    let mut journal = Journal {
        start: b"Tournament Desert, seed 7".to_vec(),
        ..Journal::default()
    };
    let mut file = None;
    let mut straight = Vec::new();
    run_skirmish(&paths, &options(OLD_FRAMES), |frame| {
        let at = frame.ctx.frame;
        if at == SAVE {
            let mut j = journal.clone();
            j.frame = at;
            let mut partition = frame.list.partition.clone();
            let save = SaveGame {
                logic: vec![(PARTITION_BLOCK_STRING.to_vec(), save_bytes(&mut partition)?)],
                journal: Some(j),
                ..SaveGame::default()
            };
            // The older layout had no start block: drop it.
            let mut written = Vec::new();
            for (name, payload) in blocks(&save.write()?)? {
                if name != START_BLOCK {
                    written.push((name, payload));
                }
            }
            file = Some(written);
        }
        if at >= OLD_FRAMES {
            return Ok(false);
        }
        straight.push((at, crc(frame.list, frame.ctx)));
        if at < SAVE {
            bot.think(frame)?;
            journal.record(at, frame.commands);
        }
        Ok(true)
    })?;
    // The blocks framed again as retail frames them.
    let mut state =
        oxide_hour_formats::save_game::GameState::with_game_state_block(MapDirectories::default());
    for (name, payload) in file.expect("the save was made") {
        if name != b"CHUNK_GameState" {
            state.add_snapshot_block(&name, Box::new(Raw(payload)));
        }
    }
    let file = state.write_save_data()?;
    assert!(blocks(&file)?.iter().any(|(n, _)| n == JOURNAL_BLOCK));

    let save = SaveGame::read(&file, MapDirectories::default())?;
    let mut resume = Resume::new(save.journal.clone().expect("a journal save"));
    assert_eq!(resume.frame(), SAVE);
    let mut resumed = Vec::new();
    run_skirmish(&paths, &options(OLD_FRAMES), |frame| {
        let at = frame.ctx.frame;
        if at == SAVE {
            save.verify(frame.list)?;
        }
        if at >= OLD_FRAMES {
            return Ok(false);
        }
        resumed.push((at, crc(frame.list, frame.ctx)));
        if resume.replaying(at) {
            resume.append(at, frame.commands)?;
        }
        Ok(true)
    })?;
    assert_eq!(straight.len(), resumed.len());
    assert_eq!(first_difference(&straight, &resumed), None);
    Ok(())
}

/// A block's payload as already transferred.
struct Raw(Vec<u8>);

impl oxide_hour_core::xfer::Snapshot for Raw {
    fn xfer(&mut self, xfer: &mut dyn oxide_hour_core::xfer::Xfer) -> io::Result<()> {
        xfer.xfer_user(&mut self.0)
    }
}
