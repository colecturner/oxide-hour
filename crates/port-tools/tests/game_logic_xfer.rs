// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CHUNK_GameLogic`'s own values survive a save and a load: a game whose
//! block is saved mid-game, its values then scrambled and the block loaded
//! back, runs on with the same logic CRC every frame as the game left alone,
//! for a bot skirmish against a GLA computer and for a corpus replay.
//!
//! The objects are not in the block yet ([`KeepObjects`]); the game that
//! loads is the same game at the same frame, so only the block's values
//! come from the file.

use iron_dunes_core::xfer::{XferLoad, XferSave};
use iron_dunes_logic::game_logic_xfer::{
    game_logic_load_post_process, xfer_game_logic, GameLogicExtras, KeepObjects,
};
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_tools::bot::{Bot, BotConfig};
use iron_dunes_tools::headless::{
    run_skirmish, InstallPaths, LiveFrame, ScenarioOptions, Seat, SkirmishOptions,
};
use iron_dunes_tools::replay::{run_replay_file, LiveSeat, ReplayOptions};
use iron_dunes_tools::save_game::CampaignBlock;
use std::io::{self, Cursor};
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

fn save_block(frame: &mut LiveFrame<'_, '_>) -> io::Result<Vec<u8>> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    let pending = xfer_game_logic(
        &mut xfer,
        frame.list,
        frame.ctx,
        &mut KeepObjects,
        &mut CampaignBlock::default(),
        frame.triggers,
        &mut GameLogicExtras {
            rank_points_to_add: 0,
        },
    )?;
    drop(pending);
    Ok(xfer.into_inner().into_inner())
}

/// Saves the block, scrambles every value it holds, loads it back and
/// checks that saving again gives the same bytes.
fn reload_block(frame: &mut LiveFrame<'_, '_>) -> io::Result<usize> {
    let saved = save_block(frame)?;
    let caves = frame.list.cave_trackers.len();

    frame.ctx.frame = 0;
    frame.ctx.players.scoring_enabled = !frame.ctx.players.scoring_enabled;
    let list = &mut *frame.list;
    list.cave_trackers.clear();
    list.rank_level_limit = -7;
    list.sell_list.clear();
    list.buildable_overrides.clear();
    list.hulk_max_lifetime_override = -5;
    list.control_bar_overrides.clear();
    list.superweapon_restriction = 0xbeef;

    let mut xfer = XferLoad::new(Cursor::new(&saved[..]));
    let mut extras = GameLogicExtras {
        rank_points_to_add: -1,
    };
    let pending = xfer_game_logic(
        &mut xfer,
        frame.list,
        frame.ctx,
        &mut KeepObjects,
        &mut CampaignBlock::default(),
        frame.triggers,
        &mut extras,
    )?;
    assert_eq!(xfer.position()?, saved.len() as u64, "the block read whole");
    game_logic_load_post_process(pending, frame.list)?;
    assert_eq!(extras.rank_points_to_add, 0);

    assert_eq!(save_block(frame)?, saved, "the loaded block saves the same");
    Ok(caves)
}

fn first_difference(a: &[(u32, u32)], b: &[(u32, u32)]) -> Option<(u32, u32, u32)> {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .find(|(a, b)| a != b)
        .map(|(a, b)| (a.0, a.1, b.1))
}

const SAVE: u32 = 3000;
const FRAMES: u32 = SAVE + 3100;

#[test]
fn a_skirmish_reloads_its_game_logic_block() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            map: Some("Tournament Desert".to_owned()),
            seed: 11,
            start_frame: 0,
            frames: FRAMES,
        },
        computer: Seat {
            faction: "FactionGLA".to_owned(),
            difficulty: Some(2),
        },
        ..SkirmishOptions::default()
    };
    let run = |reload: bool| -> io::Result<(Vec<(u32, u32)>, usize)> {
        let mut bot = Bot::new(BotConfig::for_difficulty(1));
        let mut crcs = Vec::new();
        let mut caves = 0;
        run_skirmish(&paths, &options, |frame| {
            let at = frame.ctx.frame;
            if reload && at == SAVE {
                caves = reload_block(frame)?;
            }
            if at >= FRAMES {
                return Ok(false);
            }
            crcs.push((at, crc(frame.list, frame.ctx)));
            bot.think(frame)?;
            Ok(true)
        })?;
        Ok((crcs, caves))
    };
    let (straight, _) = run(false)?;
    let (reloaded, caves) = run(true)?;
    eprintln!("cave trackers at the save: {caves}");
    assert_eq!(straight.len() as u32, FRAMES);
    assert_eq!(first_difference(&straight, &reloaded), None);
    Ok(())
}

/// A corpus replay, its block reloaded mid-game.
#[test]
fn a_corpus_replay_reloads_its_game_logic_block() -> io::Result<()> {
    const REPLAY: &str = "12-11-35_2v2_babai_ILnur_HardAI_HardAI.rep";
    const AT: u32 = 20_000;
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    // The corpus root holding `Replays\` and `Maps\`, as `user_maps.rs`
    // takes it.
    let corpus = std::env::var_os("IRON_DUNES_REPLAY_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                "/var/home/cole/Documents/Projects/iron-dunes/reference/checkouts/\
                 GeneralsReplays-src/GeneralsZH/1.04",
            )
        });
    if !corpus.join("Replays").join(REPLAY).is_file() {
        eprintln!("skipped: the replay corpus is absent");
        return Ok(());
    }
    let bytes = std::fs::read(corpus.join("Replays").join(REPLAY))?;
    let replay = iron_dunes_formats::replay::parse_replay_strict(&bytes)?;
    let run = |reload: bool| -> io::Result<Vec<(u32, u32)>> {
        let mut crcs = Vec::new();
        let mut hook = |frame: &mut LiveFrame<'_, '_>| {
            let at = frame.ctx.frame;
            if reload && at == AT {
                reload_block(frame)?;
            }
            if at >= AT - 100 {
                crcs.push((at, crc(frame.list, frame.ctx)));
            }
            Ok(at < AT + 3100)
        };
        let mut seat = LiveSeat {
            human_slot: 0,
            computer_slot: 1,
            hook: &mut hook,
            recorded: Vec::new(),
        };
        let options = ReplayOptions {
            user_data_root: Some(corpus.clone()).filter(|root| root.join("Maps").is_dir()),
            ..ReplayOptions::default()
        };
        let summary = run_replay_file(
            &paths,
            &replay,
            &options,
            &mut |_, _, _| Ok(true),
            Some(&mut seat),
        )?;
        assert!(summary.crc_mismatch.is_none(), "{:?}", summary.crc_mismatch);
        Ok(crcs)
    };
    let straight = run(false)?;
    let reloaded = run(true)?;
    assert!(straight.len() >= 3100, "{} frames", straight.len());
    assert_eq!(first_difference(&straight, &reloaded), None);
    Ok(())
}
