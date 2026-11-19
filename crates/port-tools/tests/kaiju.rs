// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Not in retail: the port's secret unit (`iron_dunes_logic::kaiju`). A
//! summon makes one Tectonyx for its human sender; a game without one
//! never loads the unit's templates; and a snapshot of a game that
//! summoned (a save, a rejoin's or a resync's) loads into a game that did
//! not and runs on with the same CRC every frame.

use iron_dunes_logic::kaiju::{KaijuState, TEMPLATE};
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_tools::bot::summon_kaiju;
use iron_dunes_tools::headless::{
    run_skirmish, InstallPaths, LiveFrame, ScenarioOptions, SkirmishOptions,
};
use iron_dunes_tools::kaiju::{kaiju_armed, summon_message, KaijuGame};
use iron_dunes_tools::logic_snapshot::LogicSnapshot;
use iron_dunes_tools::save_game::{load_logic, logic_blocks, SaveGame};
use std::io;
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL").map(PathBuf::from);
    // `IRON_DUNES_MOD_DIR` runs these in ShockWave too.
    let profile = iron_dunes_tools::headless::profile_from_env().expect("the content profile");
    Some(InstallPaths::new(PathBuf::from(game), base).with_profile(profile))
}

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

/// The live Tectonyxes: (owner's player, index).
fn tectonyxes(frame: &LiveFrame<'_, '_>) -> Vec<(usize, usize)> {
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    let Some(template) = ctx.things.find_index(TEMPLATE) else {
        return Vec::new();
    };
    list.registered
        .iter()
        .copied()
        .filter(|&i| list.objects[i].template == template && !list.objects[i].effectively_dead)
        .map(|i| {
            let team = &ctx.teams.teams[list.objects[i].team];
            (ctx.teams.prototypes[team.prototype].owner, i)
        })
        .collect()
}

const SUMMON: u32 = 300;

#[test]
fn only_port_games_offer_the_summon() {
    use iron_dunes_net::profile::{Capabilities, CAP_KAIJU};
    assert!(kaiju_armed(KaijuGame::Skirmish));
    assert!(kaiju_armed(KaijuGame::Lan(Capabilities::LOCAL)));
    // A retail peer advertises nothing, so the shared set is empty.
    assert!(!kaiju_armed(KaijuGame::Lan(Capabilities::default())));
    assert!(!kaiju_armed(KaijuGame::Lan(Capabilities(
        Capabilities::LOCAL.0 & !CAP_KAIJU
    ))));
    assert!(!kaiju_armed(KaijuGame::Campaign));
    assert!(!kaiju_armed(KaijuGame::Replay));
}

/// One summon makes one unit for the human, beside its base; a second, the
/// computer's and an observer-less repeat are ignored. The content loads
/// whole, on the summon's frame and not before.
#[test]
fn a_summon_makes_one_tectonyx_for_its_sender() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let mut start_templates = None;
    let mut seen = Vec::new();
    let summary = run_skirmish(&paths, &options(SUMMON + 400), |frame| {
        let at = frame.ctx.frame;
        let templates = frame.ctx.things.templates.len();
        let start = *start_templates.get_or_insert(templates);
        if at <= SUMMON {
            assert_eq!(templates, start, "the content loaded before the summon");
            assert_eq!(frame.list.kaiju, KaijuState::default());
        } else {
            assert!(templates > start);
            assert!(frame.list.kaiju.attempted);
            let content = frame.kaiju.and_then(|cell| cell.content());
            assert_eq!(content.and_then(|c| c.error.clone()), None);
        }
        if at == SUMMON {
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
        }
        if at == SUMMON + 100 {
            // A second summon, and the computer's.
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
            let computer = frame.computer;
            frame
                .commands
                .append(summon_message(computer, [500.0, 500.0, 0.0]));
        }
        if at > SUMMON {
            seen.push((at, tectonyxes(frame)));
        }
        Ok(at < SUMMON + 400)
    })?;
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    for (at, units) in &seen {
        assert_eq!(units.len(), 1, "frame {at}: {units:?}");
    }
    Ok(())
}

/// A game without a summon has none of the unit's templates and the same
/// state as before the unit existed.
#[test]
fn a_game_without_a_summon_never_loads_the_unit() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let mut start_templates = None;
    run_skirmish(&paths, &options(600), |frame| {
        let templates = frame.ctx.things.templates.len();
        assert_eq!(*start_templates.get_or_insert(templates), templates);
        assert!(frame.ctx.things.find_index(TEMPLATE).is_none());
        assert_eq!(frame.list.kaiju, KaijuState::default());
        assert!(frame.kaiju.is_some_and(|cell| cell.content().is_none()));
        Ok(frame.ctx.frame < 600)
    })?;
    Ok(())
}

/// Two runs with the same summon agree every frame, and the next game in
/// the same process starts without the unit (each game has its own data).
#[test]
fn a_summon_is_deterministic_and_stays_in_its_game() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let mut runs: Vec<Vec<u32>> = Vec::new();
    for _ in 0..2 {
        let mut crcs = Vec::new();
        run_skirmish(&paths, &options(SUMMON + 600), |frame| {
            if frame.ctx.frame == 0 {
                assert!(frame.ctx.things.find_index(TEMPLATE).is_none());
            }
            if frame.ctx.frame == SUMMON {
                summon_kaiju(frame, KaijuGame::Skirmish);
            }
            crcs.push(crc(frame.list, frame.ctx));
            Ok(frame.ctx.frame < SUMMON + 600)
        })?;
        runs.push(crcs);
    }
    assert_eq!(runs[0], runs[1]);
    Ok(())
}

/// A save written by the window.
fn save_of(frame: &mut LiveFrame<'_, '_>) -> io::Result<SaveGame> {
    let mut save = SaveGame::default();
    save.map.high_object_id = frame.list.next_id;
    save.map.pristine_map_name = frame.map_name.to_vec();
    save.map.embedded_map = frame.map_file.to_vec();
    save.logic = logic_blocks(frame, &save.campaign)?;
    Ok(save)
}

/// [`straight_run`]'s CRCs by frame, its save and its snapshot.
type Straight = (Vec<(u32, u32)>, SaveGame, Vec<u8>);

/// The run that never saves: the CRC of every frame from `from`, with the
/// summon on `SUMMON`, and the save (or snapshot) made before frame `at`
/// runs, before that frame's summon arrives.
fn straight_run(paths: &InstallPaths, at: u32, end: u32) -> io::Result<Straight> {
    let mut crcs = Vec::new();
    let mut saved = None;
    let mut snapshot = Vec::new();
    run_skirmish(paths, &options(end), |frame| {
        let now = frame.ctx.frame;
        if now == at {
            saved = Some(save_of(frame)?);
            snapshot = snapshot_of(frame).capture(now);
        }
        if now == SUMMON {
            summon_kaiju(frame, KaijuGame::Skirmish);
        }
        if now >= at {
            crcs.push((now, crc(frame.list, frame.ctx)));
        }
        Ok(now < end)
    })?;
    Ok((crcs, saved.expect("the save was made"), snapshot))
}

fn snapshot_of<'s, 'c>(frame: &'s mut LiveFrame<'_, 'c>) -> LogicSnapshot<'s, 'c> {
    LogicSnapshot {
        list: frame.list,
        ctx: frame.ctx,
        triggers: frame.triggers,
        waypoints: frame.waypoints,
        ai_overrides: &[],
        ai_base: None,
        kaiju: frame.kaiju,
    }
}

/// How the second game takes the state.
#[derive(Clone, Copy, Debug)]
enum Take {
    /// A save loaded at the fresh game's first frame.
    Save,
    /// A rejoin's or a resync's snapshot restored into a running game of
    /// the same start, which made other name keys since (no summon).
    Snapshot,
}

fn loaded_run(
    paths: &InstallPaths,
    at: u32,
    end: u32,
    take: Take,
    save: &SaveGame,
    snapshot: &[u8],
) -> io::Result<Vec<(u32, u32)>> {
    let load_at = match take {
        Take::Save => 0,
        Take::Snapshot => at,
    };
    let mut crcs = Vec::new();
    let mut loaded = false;
    run_skirmish(paths, &options(end), |frame| {
        if !loaded && frame.ctx.frame == load_at {
            match take {
                Take::Save => {
                    load_logic(frame, save)?;
                }
                Take::Snapshot => snapshot_of(frame).restore(at, snapshot)?,
            }
            assert_eq!(frame.ctx.frame, at);
            loaded = true;
        }
        let now = frame.ctx.frame;
        if loaded && now == SUMMON {
            summon_kaiju(frame, KaijuGame::Skirmish);
        }
        if loaded {
            crcs.push((now, crc(frame.list, frame.ctx)));
        }
        Ok(now < end)
    })?;
    Ok(crcs)
}

/// Saves and snapshots made after the summon, and one made on the summon's
/// frame before its message arrives, load into a game that never summoned
/// and run on as the game that made them.
#[test]
fn a_snapshot_around_a_summon_loads_into_a_game_without_one() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    for at in [SUMMON, SUMMON + 200] {
        let end = at + 600;
        let (straight, save, snapshot) = straight_run(&paths, at, end)?;
        assert!(!snapshot.is_empty());
        assert_eq!(
            iron_dunes_logic::snapshot::kaiju_attempted(&snapshot)?,
            at > SUMMON
        );
        for take in [Take::Save, Take::Snapshot] {
            let loaded = loaded_run(&paths, at, end, take, &save, &snapshot)?;
            let difference = straight
                .iter()
                .zip(&loaded)
                .find(|(a, b)| a != b)
                .map(|(a, b)| (a.0, a.1, b.1));
            assert_eq!(straight.len(), loaded.len(), "{take:?} at {at}");
            assert_eq!(difference, None, "{take:?} at {at}");
        }
    }
    Ok(())
}
