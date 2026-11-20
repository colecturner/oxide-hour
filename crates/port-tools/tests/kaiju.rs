// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Not in retail: the port's secret unit (`oxide_hour_logic::kaiju`). A
//! summon makes one Tectonyx for its human sender; a game without one
//! never loads the unit's templates; and a snapshot of a game that
//! summoned (a save, a rejoin's or a resync's) loads into a game that did
//! not and runs on with the same CRC every frame.

use oxide_hour_logic::kaiju::{KaijuState, TEMPLATE};
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList};
use oxide_hour_tools::bot::summon_kaiju;
use oxide_hour_tools::headless::{
    run_skirmish, InstallPaths, LiveFrame, ScenarioOptions, SkirmishOptions,
};
use oxide_hour_tools::kaiju::{kaiju_armed, summon_message, KaijuGame};
use oxide_hour_tools::logic_snapshot::LogicSnapshot;
use oxide_hour_tools::save_game::{load_logic, logic_blocks, SaveGame};
use std::io;
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    // `OXIDE_HOUR_MOD_DIR` runs these in ShockWave too.
    let profile = oxide_hour_tools::headless::profile_from_env().expect("the content profile");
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
    use oxide_hour_net::profile::{Capabilities, CAP_KAIJU};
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

/// When [`order_breath`] runs: once the unit has come up out of the ground.
const BREATH: u32 = SUMMON + oxide_hour_logic::kaiju::EMERGE_FRAMES + 10;

/// An enemy Crusader 170 east of the Tectonyx, inside the breath's range
/// and outside the stomp's, and the human's order to attack it. Its id.
fn order_breath(frame: &mut LiveFrame<'_, '_>) -> io::Result<ObjectId> {
    use oxide_hour_logic::command_list::GameMessage;
    use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
    use oxide_hour_logic::object::{new_object, set_position};
    const MSG_DO_ATTACK_OBJECT: i32 = 1059;
    let (_, kj) = tectonyxes(frame)[0];
    let p = frame.list.objects[kj].position;
    let crusader = frame
        .ctx
        .things
        .find_index(b"AmericaTankCrusader")
        .expect("a Crusader");
    let team = frame.ctx.players.players[frame.computer].default_team;
    let index = new_object(frame.list, frame.ctx, crusader, team, 0)?;
    set_position(frame.list, frame.ctx, index, [p[0] + 170.0, p[1], p[2]])?;
    let target = frame.list.objects[index].id;
    let human = frame.human as i32;
    let mut select = GameMessage::new(MSG_CREATE_SELECTED_GROUP, human);
    select.append_boolean_argument(true);
    select.append_object_id_argument(frame.list.objects[kj].id);
    frame.commands.append(select);
    let mut attack = GameMessage::new(MSG_DO_ATTACK_OBJECT, human);
    attack.append_object_id_argument(target);
    frame.commands.append(attack);
    Ok(target)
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
fn straight_run(paths: &InstallPaths, at: u32, end: u32, breath: bool) -> io::Result<Straight> {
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
        if breath && now == BREATH {
            order_breath(frame)?;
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
    breath: bool,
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
        if loaded && breath && now == BREATH {
            order_breath(frame)?;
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
    // Mid-emergence, after it, and with a breath ordered: mid wind-up,
    // between the pulses with two beams alive, and with the finale's beam
    // alive and the nuke's shell in flight.
    for (at, breath) in [
        (SUMMON, false),
        (SUMMON + 40, false),
        (SUMMON + 200, false),
        (BREATH + 10, true),
        (BREATH + 70, true),
        (BREATH + 95, true),
    ] {
        let end = at + 600;
        let (straight, save, snapshot) = straight_run(&paths, at, end, breath)?;
        assert!(!snapshot.is_empty());
        assert_eq!(
            oxide_hour_logic::snapshot::kaiju_attempted(&snapshot)?,
            at > SUMMON
        );
        for take in [Take::Save, Take::Snapshot] {
            let loaded = loaded_run(&paths, at, end, take, &save, &snapshot, breath)?;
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

/// The breath: a tank 170 away, ordered attacked, draws one wind-up
/// (`PREATTACK_A`, 800 ms, once per clip), then three pulses a second apart,
/// each a beam that lives 30 frames (its `LifetimeUpdate`'s whole life). The
/// second pulse's historic bonus fires the surge, a wider beam for the same
/// 30 frames, and through the relay's delayed damage (a second at 170 a
/// second) the finale with the third pulse, whose own bonus sends the mini
/// nuke's shell, which leaves the retail radiation field where the tank was.
/// Twice the same.
#[test]
fn the_breath_builds_for_three_pulses_then_the_finale_sends_the_nuke() -> io::Result<()> {
    use oxide_hour_logic::body::health;
    use std::collections::BTreeMap;
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    const STAGES: [&[u8]; 3] = [
        b"IronDunes_TectonyxBreathBeam",
        b"IronDunes_TectonyxBreathSurgeBeam",
        b"IronDunes_TectonyxBreathFinaleBeam",
    ];
    const SHELL: &[u8] = b"IronDunes_TectonyxNukeShell";
    let preattack = oxide_hour_logic::art::condition_bit("PREATTACK_A");
    let mut runs = Vec::new();
    for _ in 0..2 {
        let mut crcs = Vec::new();
        let mut tank = None;
        // Each beam's id: its first and last frame and its stage.
        let mut beams: BTreeMap<u32, (u32, u32, usize)> = BTreeMap::new();
        let mut healths = Vec::new();
        let mut preattack_frames = Vec::new();
        let mut shells = Vec::new();
        let mut field: Option<(u32, f32)> = None;
        let mut tank_at = [0.0f32; 3];
        let end = BREATH + 200;
        let summary = run_skirmish(&paths, &options(end), |frame| {
            let now = frame.ctx.frame;
            if now == SUMMON {
                assert!(summon_kaiju(frame, KaijuGame::Skirmish));
            }
            if now == BREATH {
                tank = Some(order_breath(frame)?);
            }
            if let Some(&(_, kj)) = tectonyxes(frame).first() {
                if frame.list.objects[kj].module_conditions & preattack != 0 {
                    preattack_frames.push(now);
                }
            }
            let things = &frame.ctx.things;
            let stages = STAGES.map(|name| things.find_index(name));
            let shell = things.find_index(SHELL);
            let radiation = things.find_index(b"RadiationFieldMedium");
            if let Some(p) = tank.and_then(|id| frame.list.find(id)) {
                tank_at = frame.list.objects[p].position;
                healths.push((now, health(&frame.list.objects[p])));
            }
            for &i in &frame.list.registered {
                let o = &frame.list.objects[i];
                let t = Some(o.template);
                if let Some(stage) = stages.iter().position(|&s| s.is_some() && s == t) {
                    let e = beams.entry(o.id).or_insert((now, now, stage));
                    e.1 = now;
                }
                if t == shell {
                    shells.push(now);
                }
                if t == radiation && field.is_none() {
                    let d = (o.position[0] - tank_at[0]).hypot(o.position[1] - tank_at[1]);
                    field = Some((now, d));
                }
            }
            crcs.push(crc(frame.list, frame.ctx));
            Ok(now < end)
        })?;
        assert!(summary.stop.is_none(), "{:?}", summary.stop);
        let stage = |k: usize| -> Vec<(u32, u32)> {
            beams
                .values()
                .filter(|b| b.2 == k)
                .map(|b| (b.0, b.1 - b.0 + 1))
                .collect()
        };
        let pulses = stage(0);
        assert!(pulses.len() >= 3, "{beams:?}");
        let first = pulses[0].0;
        // Three pulses a second apart, each beam 30 frames.
        assert_eq!(
            pulses[..3],
            [(first, 30), (first + 30, 30), (first + 60, 30)],
            "{beams:?}"
        );
        // One wind-up, the 24 frames before the first pulse, none between.
        for f in first - 24..first {
            assert!(preattack_frames.contains(&f), "no wind-up on {f}");
        }
        assert!(!preattack_frames
            .iter()
            .any(|&f| f >= first && f < first + 90));
        // The surge with the second pulse, the finale with the third.
        assert_eq!(stage(1).first(), Some(&(first + 30, 30)), "{beams:?}");
        assert_eq!(stage(2).first(), Some(&(first + 60, 30)), "{beams:?}");
        // The tank loses health on the first two pulses.
        let at = |f: u32| healths.iter().find(|h| h.0 == f).map(|h| h.1);
        assert!(at(first) < at(first - 1), "{healths:?}");
        assert!(at(first + 30) < at(first), "{healths:?}");
        // The nuke's shell leaves with the finale and lands as it fades.
        assert_eq!(shells.first(), Some(&(first + 60)), "{shells:?}");
        let (fat, d) = field.expect("the nuke's radiation field");
        assert!(fat > first + 80 && fat <= first + 95, "field at {fat}");
        assert!(d < 20.0, "field {d} from the tank");
        runs.push((crcs, beams, shells, fat));
    }
    assert_eq!(runs[0], runs[1]);
    Ok(())
}

/// A summoned Tectonyx comes up out of the ground for the 91 frames of its
/// emergence: held, unselectable, masked and drawn coming up (`USER_1`),
/// unhurt by an enemy Crusader beside it, which it leaves alone; then it is
/// itself again and finds the Crusader.
#[test]
fn a_tectonyx_comes_up_out_of_the_ground_before_it_can_act() -> io::Result<()> {
    use oxide_hour_logic::body::health;
    use oxide_hour_logic::kaiju::EMERGE_FRAMES;
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let user_1 = oxide_hour_logic::art::condition_bit("USER_1");
    const UNSELECTABLE_MASKED: u128 = (1 << 4) | (1 << 22);
    let held = 1u32 << oxide_hour_data::module::DISABLED_HELD;
    let mut states = Vec::new();
    let mut crusader = None;
    let mut crusader_health = Vec::new();
    let end = SUMMON + EMERGE_FRAMES + 120;
    let summary = run_skirmish(&paths, &options(end), |frame| {
        let now = frame.ctx.frame;
        if now == SUMMON {
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
        }
        if now == SUMMON + 5 {
            crusader = Some(enemy_crusader(frame, 120.0)?);
        }
        if let Some(&(_, kj)) = tectonyxes(frame).first() {
            let o = &frame.list.objects[kj];
            states.push((
                now,
                o.module_conditions & user_1 != 0,
                o.status & UNSELECTABLE_MASKED == UNSELECTABLE_MASKED,
                o.disabled_mask & held != 0,
                health(o),
            ));
        }
        if let Some(i) = crusader.and_then(|id| frame.list.find(id)) {
            crusader_health.push((now, health(&frame.list.objects[i])));
        }
        Ok(now < end)
    })?;
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    let made = states.first().map(|s| s.0).expect("a Tectonyx");
    for &(now, rising, masked, is_held, hp) in &states {
        let emerging = now < made + EMERGE_FRAMES;
        assert_eq!(
            (rising, masked, is_held),
            (emerging, emerging, emerging),
            "frame {now} (made {made})"
        );
        if emerging {
            assert_eq!(hp, 12000.0, "frame {now}: hurt while coming up");
        }
    }
    let full = crusader_health.first().map(|h| h.1).expect("the Crusader");
    let hurt = crusader_health.iter().find(|h| h.1 < full).map(|h| h.0);
    assert!(
        hurt.is_some_and(|f| f >= made + EMERGE_FRAMES),
        "{crusader_health:?}"
    );
    Ok(())
}

/// An enemy Crusader `dist` east of the human's Tectonyx, with no order.
fn enemy_crusader(frame: &mut LiveFrame<'_, '_>, dist: f32) -> io::Result<ObjectId> {
    use oxide_hour_logic::object::{new_object, set_position};
    let (_, kj) = tectonyxes(frame)[0];
    let p = frame.list.objects[kj].position;
    let template = frame
        .ctx
        .things
        .find_index(b"AmericaTankCrusader")
        .expect("a Crusader");
    let team = frame.ctx.players.players[frame.computer].default_team;
    let index = new_object(frame.list, frame.ctx, template, team, 0)?;
    set_position(frame.list, frame.ctx, index, [p[0] + dist, p[1], p[2]])?;
    Ok(frame.list.objects[index].id)
}

/// An idle Tectonyx finds an idle enemy Crusader inside its breath's range
/// by itself (`AutoAcquireEnemiesWhenIdle`) and kills it, and the
/// Crusader's shell hurts it: 60 ARMOR_PIERCING through the armor's DEFAULT
/// 30% is 18.
#[test]
fn an_idle_tectonyx_acquires_a_crusader_and_takes_its_fire() -> io::Result<()> {
    use oxide_hour_logic::body::health;
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let place = SUMMON + oxide_hour_logic::kaiju::EMERGE_FRAMES + 30;
    let end = place + 300;
    let mut kj_health = Vec::new();
    let mut crusader = None;
    let mut crusader_dead = None;
    let summary = run_skirmish(&paths, &options(end), |frame| {
        let now = frame.ctx.frame;
        if now == SUMMON {
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
        }
        if now == place {
            crusader = Some(enemy_crusader(frame, 200.0)?);
        }
        if let Some(&(_, kj)) = tectonyxes(frame).first() {
            kj_health.push(health(&frame.list.objects[kj]));
        }
        if let Some(id) = crusader {
            let gone = frame
                .list
                .find(id)
                .is_none_or(|i| health(&frame.list.objects[i]) <= 0.0);
            if gone && crusader_dead.is_none() {
                crusader_dead = Some(now);
            }
        }
        Ok(now < end)
    })?;
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    assert!(crusader_dead.is_some(), "the idle Tectonyx never killed it");
    let losses: Vec<f32> = kj_health
        .windows(2)
        .map(|w| w[0] - w[1])
        .filter(|&d| d > 0.0)
        .collect();
    assert!(losses.contains(&18.0), "{losses:?}");
    Ok(())
}

/// Rangers beside the tanks do not stall it: ordered on one Crusader, the
/// Tectonyx kills it, then finds the rest by itself and breathes on them,
/// clip after clip. The stomp was once preferred against infantry (and is
/// still the breath's equal in damage on a Ranger): chosen for a Ranger out
/// of its 40, the idle Tectonyx never closed and never fired again.
#[test]
fn a_tectonyx_keeps_fighting_with_rangers_beside_the_tanks() -> io::Result<()> {
    use oxide_hour_logic::object::{new_object, set_position};
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    // The recorded fight's enemies, from the Tectonyx.
    const ENEMIES: [(&[u8], f32, f32); 10] = [
        (b"AmericaTankCrusader", 110.0, 43.0),
        (b"AmericaTankCrusader", 145.0, 105.0),
        (b"AmericaTankCrusader", 160.0, -15.0),
        (b"AmericaTankPaladin", 190.0, 60.0),
        (b"AmericaTankCrusader", 220.0, 125.0),
        (b"AmericaInfantryRanger", 55.0, 135.0),
        (b"AmericaInfantryRanger", 67.0, 147.0),
        (b"AmericaInfantryRanger", 79.0, 133.0),
        (b"AmericaInfantryRanger", 63.0, 121.0),
        (b"AmericaInfantryRanger", 75.0, 115.0),
    ];
    let place = SUMMON + oxide_hour_logic::kaiju::EMERGE_FRAMES + 10;
    let end = place + 900;
    let mut pulses = std::collections::BTreeSet::new();
    let summary = run_skirmish(&paths, &options(end), |frame| {
        let now = frame.ctx.frame;
        if now == SUMMON {
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
        }
        if now == place {
            use oxide_hour_logic::command_list::GameMessage;
            use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
            let (_, kj) = tectonyxes(frame)[0];
            let p = frame.list.objects[kj].position;
            let team = frame.ctx.players.players[frame.computer].default_team;
            let mut first = None;
            for (name, dx, dy) in ENEMIES {
                let t = frame.ctx.things.find_index(name).expect("a template");
                let i = new_object(frame.list, frame.ctx, t, team, 0)?;
                set_position(frame.list, frame.ctx, i, [p[0] + dx, p[1] + dy, p[2]])?;
                first.get_or_insert(frame.list.objects[i].id);
            }
            let human = frame.human as i32;
            let mut select = GameMessage::new(MSG_CREATE_SELECTED_GROUP, human);
            select.append_boolean_argument(true);
            select.append_object_id_argument(frame.list.objects[kj].id);
            frame.commands.append(select);
            let mut attack = GameMessage::new(1059, human);
            attack.append_object_id_argument(first.expect("placed"));
            frame.commands.append(attack);
        }
        if let Some(beam) = frame.ctx.things.find_index(b"IronDunes_TectonyxBreathBeam") {
            for &i in &frame.list.registered {
                if frame.list.objects[i].template == beam {
                    pulses.insert(frame.list.objects[i].id);
                }
            }
        }
        Ok(now < end)
    })?;
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    // A clip of three every 8.5 s: at least two more after the ordered one.
    assert!(pulses.len() >= 9, "{} pulses", pulses.len());
    Ok(())
}

/// When the power tests act: once the unit has come up.
const READY: u32 = SUMMON + oxide_hour_logic::kaiju::EMERGE_FRAMES + 5;

/// The human selects its Tectonyx and uses `power`, at `at` or without a
/// target, as the control bar sends it (`MSG_DO_SPECIAL_POWER` and
/// `MSG_DO_SPECIAL_POWER_AT_LOCATION`, from the selection).
fn use_power(frame: &mut LiveFrame<'_, '_>, power: &[u8], at: Option<[f32; 3]>) {
    use oxide_hour_logic::command_list::GameMessage;
    use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
    use oxide_hour_logic::object::INVALID_ID;
    let (_, kj) = tectonyxes(frame)[0];
    let id = oxide_hour_logic::client_action::special_power_id(frame.ctx, power).expect("a power");
    let human = frame.human as i32;
    let mut select = GameMessage::new(MSG_CREATE_SELECTED_GROUP, human);
    select.append_boolean_argument(true);
    select.append_object_id_argument(frame.list.objects[kj].id);
    frame.commands.append(select);
    let m = match at {
        None => {
            let mut m = GameMessage::new(1040, human);
            m.append_integer_argument(id as i32)
                .append_integer_argument(0)
                .append_object_id_argument(INVALID_ID);
            m
        }
        Some(pos) => {
            let mut m = GameMessage::new(1041, human);
            m.append_integer_argument(id as i32)
                .append_location_argument(pos)
                .append_real_argument(-100.0)
                .append_object_id_argument(INVALID_ID)
                .append_integer_argument(0)
                .append_object_id_argument(INVALID_ID);
            m
        }
    };
    frame.commands.append(m);
}

/// How many of the Tectonyx's four powers are ready, as the control bar
/// shows them (`SpecialPowerModule::getPercentReady`).
fn ready_powers(frame: &LiveFrame<'_, '_>) -> usize {
    let (_, kj) = tectonyxes(frame)[0];
    [
        &b"IronDunes_TectonyxPowerBreath"[..],
        b"IronDunes_TectonyxPowerStomp",
        b"IronDunes_TectonyxPowerRoar",
        b"IronDunes_TectonyxPowerBurrow",
    ]
    .iter()
    .filter(|p| {
        oxide_hour_logic::client_action::percent_ready(frame.list, frame.ctx, kj, p)
            .is_some_and(|r| r >= 1.0)
    })
    .count()
}

/// A unit of `template` for `player`, `offset` from the Tectonyx.
fn place(
    frame: &mut LiveFrame<'_, '_>,
    template: &[u8],
    player: usize,
    offset: [f32; 2],
) -> io::Result<ObjectId> {
    use oxide_hour_logic::object::{new_object, set_position};
    let (_, kj) = tectonyxes(frame)[0];
    let p = frame.list.objects[kj].position;
    let t = frame.ctx.things.find_index(template).expect("a unit");
    let team = frame.ctx.players.players[player].default_team;
    let index = new_object(frame.list, frame.ctx, t, team, 0)?;
    let at = [p[0] + offset[0], p[1] + offset[1], p[2]];
    set_position(frame.list, frame.ctx, index, at)?;
    Ok(frame.list.objects[index].id)
}

/// How many objects of `template` there are.
fn count_of(frame: &LiveFrame<'_, '_>, template: &[u8]) -> usize {
    let Some(t) = frame.ctx.things.find_index(template) else {
        return 0;
    };
    let list = &*frame.list;
    list.registered
        .iter()
        .filter(|&&i| list.objects[i].template == t)
        .count()
}

/// Whether the object is gone or dead.
fn dead(frame: &LiveFrame<'_, '_>, id: ObjectId) -> bool {
    frame
        .list
        .find(id)
        .is_none_or(|i| oxide_hour_logic::body::health(&frame.list.objects[i]) <= 0.0)
}

/// All four powers are ready when it comes up. The stomp, with no target,
/// plays its action (`FIRING_C`) and leaves its quake under the Tectonyx,
/// which goes off as the action lands: Rangers beside it die, a
/// Crusader 100 away is hurt and thrown off the ground, and a second stomp
/// inside its 15 second reload does nothing.
#[test]
fn the_stomp_crushes_infantry_throws_tanks_and_reloads() -> io::Result<()> {
    use oxide_hour_logic::body::health;
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let end = READY + 60;
    let (mut rangers, mut crusader) = (Vec::new(), None);
    let (mut quakes, mut ready, mut rangers_dead) = (Vec::new(), Vec::new(), None);
    let (mut crusader_health, mut lift) = (Vec::new(), 0.0f32);
    let firing_c = oxide_hour_logic::art::condition_bit("FIRING_C");
    let mut stomping = Vec::new();
    let summary = run_skirmish(&paths, &options(end), |frame| {
        let now = frame.ctx.frame;
        if now == SUMMON {
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
        }
        if now == READY {
            let computer = frame.computer;
            for dy in [-30.0, 30.0] {
                rangers.push(place(
                    frame,
                    b"AmericaInfantryRanger",
                    computer,
                    [25.0, dy],
                )?);
            }
            crusader = Some(place(
                frame,
                b"AmericaTankCrusader",
                computer,
                [-100.0, 0.0],
            )?);
            ready.push((now, ready_powers(frame)));
            use_power(frame, b"IronDunes_TectonyxPowerStomp", None);
        }
        if now == READY + 20 {
            use_power(frame, b"IronDunes_TectonyxPowerStomp", None);
        }
        if now >= READY {
            let (_, kj) = tectonyxes(frame)[0];
            if frame.list.objects[kj].module_conditions & firing_c != 0 {
                stomping.push(now);
            }
        }
        if now > READY {
            ready.push((now, ready_powers(frame)));
            quakes.push(count_of(frame, b"IronDunes_TectonyxQuakeSource"));
            if rangers_dead.is_none() && rangers.iter().all(|&id| dead(frame, id)) {
                rangers_dead = Some(now);
            }
            if let Some(i) = crusader.and_then(|id| frame.list.find(id)) {
                let o = &frame.list.objects[i];
                crusader_health.push(health(o));
                let ground = frame
                    .ctx
                    .terrain
                    .map_or(0.0, |t| t.ground_height(o.position[0], o.position[1]));
                lift = lift.max(o.position[2] - ground);
            }
        }
        Ok(now < end)
    })?;
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    assert_eq!(
        ready[0],
        (READY, 4),
        "every power is ready when it comes up"
    );
    assert!(ready[1..].iter().all(|r| r.1 == 3), "{ready:?}");
    // One quake, for a few frames, from the first stomp only.
    let first = quakes.iter().position(|&q| q == 1).expect("a quake");
    let rest = &quakes[first..];
    let last = first + rest.iter().position(|&q| q == 0).expect("the quake ends");
    assert!(quakes[..first].iter().all(|&q| q == 0), "{quakes:?}");
    assert!(quakes[last..].iter().all(|&q| q == 0), "{quakes:?}");
    // The quake goes off as the action lands, half a second in.
    assert!(
        rangers_dead.is_some_and(|f| (READY + 14..=READY + 20).contains(&f)),
        "{rangers_dead:?}"
    );
    // The action plays for its 40 frames from the use (the frame after the
    // order is sent), the first stomp's only.
    assert_eq!(stomping.first(), Some(&(READY + 1)), "{stomping:?}");
    assert_eq!(stomping.len(), 40, "{stomping:?}");
    assert!(
        stomping.windows(2).all(|w| w[1] == w[0] + 1),
        "{stomping:?}"
    );
    assert!(
        crusader_health.first() > crusader_health.last(),
        "{crusader_health:?}"
    );
    assert!(lift > 1.0, "the Crusader was not thrown: {lift}");
    Ok(())
}

/// The roar: an enemy Ranger 120 away is frozen (`DISABLED_EMP`, a
/// leaflet's), and the human's own Ranger beside it is enthusiastic (a
/// propaganda tower's weapon bonus) until the echo ends and a little after.
#[test]
fn the_roar_freezes_enemy_infantry_and_rouses_its_side() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    const DISABLED_EMP: u32 = 1 << 2;
    const ENTHUSIASTIC: u32 = 1 << 8;
    let end = READY + 400;
    let (mut enemy, mut ally) = (None, None);
    let mut states = Vec::new();
    let preattack_c = oxide_hour_logic::art::condition_bit("PREATTACK_C");
    let mut roaring = Vec::new();
    let summary = run_skirmish(&paths, &options(end), |frame| {
        let now = frame.ctx.frame;
        if now == SUMMON {
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
        }
        if now == READY {
            let (computer, human) = (frame.computer, frame.human);
            enemy = Some(place(
                frame,
                b"AmericaInfantryRanger",
                computer,
                [0.0, 120.0],
            )?);
            ally = Some(place(frame, b"AmericaInfantryRanger", human, [0.0, -60.0])?);
            use_power(frame, b"IronDunes_TectonyxPowerRoar", None);
        }
        if now >= READY {
            let (_, kj) = tectonyxes(frame)[0];
            if frame.list.objects[kj].module_conditions & preattack_c != 0 {
                roaring.push(now);
            }
        }
        if now > READY {
            let get = |id: Option<ObjectId>| id.and_then(|id| frame.list.find(id));
            let a = &frame.list.objects[get(ally).expect("the ally")];
            // The Tectonyx may kill the frozen Ranger; until then, frozen.
            let frozen =
                get(enemy).map(|e| frame.list.objects[e].disabled_mask & DISABLED_EMP != 0);
            states.push((
                now,
                frozen,
                a.weapon_bonus_condition & ENTHUSIASTIC != 0,
                count_of(frame, b"IronDunes_TectonyxRoarSource"),
            ));
        }
        Ok(now < end)
    })?;
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    // The roar's action: two seconds from the frame after the order.
    assert_eq!(roaring.first(), Some(&(READY + 1)), "{roaring:?}");
    assert_eq!(roaring.len(), 60, "{roaring:?}");
    assert!(roaring.windows(2).all(|w| w[1] == w[0] + 1), "{roaring:?}");
    let at = |f: u32| *states.iter().find(|s| s.0 == f).expect("a frame");
    // Frozen at once and roused within the first scan, for the 8 s echo.
    let (_, frozen, _, roars) = at(READY + 2);
    assert_eq!((frozen, roars), (Some(true), 1));
    // From the frame after the roar's own, for as long as it echoes.
    let mut echo = states
        .iter()
        .filter(|s| s.0 > READY + 1 && s.0 < READY + 240);
    assert!(echo.all(|s| s.1 != Some(false)), "{states:?}");
    let (_, _, roused, roars) = at(READY + 40);
    assert_eq!((roused, roars), (true, 1));
    let (_, _, roused, roars) = at(READY + 200);
    assert_eq!((roused, roars), (true, 1));
    // Gone afterwards: the echo's helper and the bonus.
    let (_, _, roused, roars) = at(READY + 390);
    assert_eq!((roused, roars), (false, 0));
    Ok(())
}

/// The breath at a spot: the Tectonyx breathes on the ground 160 east,
/// whether or not anything is there, and the Crusader standing on it is
/// burned; the power then reloads.
#[test]
fn the_breath_power_burns_the_spot_it_is_aimed_at() -> io::Result<()> {
    use oxide_hour_logic::body::health;
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let firing_a = oxide_hour_logic::art::condition_bit("FIRING_A");
    let end = READY + 300;
    let mut crusader = None;
    let (mut fired, mut health_seen, mut ready) = (None, Vec::new(), Vec::new());
    let summary = run_skirmish(&paths, &options(end), |frame| {
        let now = frame.ctx.frame;
        if now == SUMMON {
            assert!(summon_kaiju(frame, KaijuGame::Skirmish));
        }
        if now == READY {
            let (_, kj) = tectonyxes(frame)[0];
            let p = frame.list.objects[kj].position;
            let computer = frame.computer;
            crusader = Some(place(
                frame,
                b"AmericaTankCrusader",
                computer,
                [160.0, 0.0],
            )?);
            use_power(
                frame,
                b"IronDunes_TectonyxPowerBreath",
                Some([p[0] + 160.0, p[1], p[2]]),
            );
        }
        if now > READY {
            let (_, kj) = tectonyxes(frame)[0];
            if fired.is_none() && frame.list.objects[kj].module_conditions & firing_a != 0 {
                fired = Some(now);
            }
            ready.push(ready_powers(frame));
            if let Some(i) = crusader.and_then(|id| frame.list.find(id)) {
                health_seen.push(health(&frame.list.objects[i]));
            } else {
                health_seen.push(0.0);
            }
        }
        Ok(now < end)
    })?;
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    assert!(fired.is_some(), "it never breathed");
    assert!(ready.iter().all(|&r| r == 3), "{ready:?}");
    assert!(health_seen.first() > health_seen.last(), "{health_seen:?}");
    Ok(())
}

/// The burrow: pointed 400 east, the Tectonyx digs in where it stands
/// (`USER_2`, held and masked) for the dig and the time it takes to travel
/// there, then comes up at the spot as from a summon (`USER_1`), and the
/// mark it left is gone. It stays in its player's selection all the while,
/// though a Ranger dies mid-dig (`deselectObject` for every player keeps
/// only selectable members), so the bar keeps its buttons. Twice with the
/// same seed, the same CRC every frame.
#[test]
fn a_burrow_moves_it_under_the_ground_to_the_spot() -> io::Result<()> {
    use oxide_hour_logic::kaiju::{DIG_FRAMES, EMERGE_FRAMES};
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let (user_1, user_2) = (
        oxide_hour_logic::art::condition_bit("USER_1"),
        oxide_hour_logic::art::condition_bit("USER_2"),
    );
    const UNSELECTABLE: u128 = 1 << 4;
    const MASKED: u128 = 1 << 22;
    let travel = 100;
    let end = READY + DIG_FRAMES + travel + EMERGE_FRAMES + 30;
    let mut runs = Vec::new();
    for _ in 0..2 {
        let mut target = None;
        let mut ranger = None;
        let mut ranger_died = false;
        let mut states = Vec::new();
        let mut crcs = Vec::new();
        let summary = run_skirmish(&paths, &options(end), |frame| {
            let now = frame.ctx.frame;
            if now == SUMMON {
                assert!(summon_kaiju(frame, KaijuGame::Skirmish));
            }
            if now == READY {
                let (_, kj) = tectonyxes(frame)[0];
                let p = frame.list.objects[kj].position;
                let to = [p[0] + 400.0, p[1], p[2]];
                target = Some(to);
                use_power(frame, b"IronDunes_TectonyxPowerBurrow", Some(to));
                ranger = Some(place(
                    frame,
                    b"AmericaInfantryRanger",
                    frame.computer,
                    [0.0, 600.0],
                )?);
            }
            if now == READY + 30 {
                use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
                use oxide_hour_logic::body::{self, DamageInfo};
                let r = frame.list.find(ranger.expect("a ranger")).expect("alive");
                let info = DamageInfo {
                    damage_type: DAMAGE_TYPE_NAMES
                        .iter()
                        .position(|n| *n == "UNRESISTABLE")
                        .expect("a damage type"),
                    death_type: DEATH_NAMES
                        .iter()
                        .position(|n| *n == "NORMAL")
                        .expect("a death type"),
                    source: None,
                    amount: body::max_health(&frame.list.objects[r]),
                    kill: true,
                    status_type: 0,
                };
                body::attempt_damage(frame.list, frame.ctx, r, &info)?;
            }
            if now == READY + 31 {
                ranger_died = dead(frame, ranger.expect("a ranger"));
            }
            if now > READY {
                let (_, kj) = tectonyxes(frame)[0];
                let o = &frame.list.objects[kj];
                let id = o.id;
                let selected = frame
                    .list
                    .selections
                    .current(frame.human)
                    .is_some_and(|s| s.ids().contains(&id));
                states.push((
                    now,
                    o.module_conditions & user_2 != 0,
                    o.module_conditions & user_1 != 0,
                    o.status & (UNSELECTABLE | MASKED) == MASKED,
                    o.position,
                    count_of(frame, b"IronDunes_TectonyxBurrowMark"),
                    selected,
                ));
            }
            crcs.push(crc(frame.list, frame.ctx));
            Ok(now < end)
        })?;
        assert!(summary.stop.is_none(), "{:?}", summary.stop);
        let to = target.expect("the spot");
        let start = states[0].4;
        // Digging from the frame after the order, where it stood.
        let dig = states.iter().position(|s| s.1).expect("it dug");
        assert!(dig <= 2, "{:?}", &states[..4]);
        let up = states.iter().position(|s| s.2).expect("it came up");
        assert!(ranger_died);
        assert!(states.iter().all(|s| s.6), "dropped from the selection");
        for s in &states[dig..up] {
            assert!(s.1 && s.3 && s.4 == start && s.5 == 1, "{s:?}");
        }
        // 400 at 4 a frame is 100 frames down after the dig.
        assert_eq!(up - dig, (DIG_FRAMES + travel) as usize);
        let (_, digging, rising, masked, pos, marks, _) = states[up];
        assert!(!digging && rising && masked && marks == 0);
        let (dx, dy) = (pos[0] - to[0], pos[1] - to[1]);
        assert!((dx * dx + dy * dy).sqrt() < 60.0, "{pos:?} for {to:?}");
        let (_, digging, rising, masked, _, _, _) = *states.last().unwrap();
        assert!(!digging && !rising && !masked);
        runs.push(crcs);
    }
    assert_eq!(runs[0], runs[1]);
    Ok(())
}
