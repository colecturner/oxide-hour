// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CHUNK_GameLogic`'s own values survive a save and a load: a game whose
//! block is saved mid-game, its values then scrambled and the block loaded
//! back, runs on with the same logic CRC every frame as the game left alone,
//! for a bot skirmish against a GLA computer and for a corpus replay.
//!
//! The objects load in place: the game that loads is the same game at the
//! same frame, each object's own values scrambled first. Module classes
//! without an xfer yet are listed.

use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::snapshot::{self, GameState};
use iron_dunes_tools::bot::{Bot, BotConfig};
use iron_dunes_tools::headless::{
    run_campaign_game, run_skirmish, CampaignGame, InstallPaths, LiveFrame, ScenarioOptions, Seat,
    SkirmishOptions,
};
use iron_dunes_tools::replay::{run_replay_file, LiveSeat, ReplayOptions};
use iron_dunes_tools::save_game::CampaignBlock;
use std::collections::BTreeSet;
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

fn save_block(frame: &mut LiveFrame<'_, '_>) -> io::Result<(Vec<u8>, BTreeSet<Vec<u8>>)> {
    snapshot::save_reporting(&mut GameState {
        list: frame.list,
        ctx: frame.ctx,
        triggers: frame.triggers,
        waypoints: frame.waypoints,
        campaign: &mut CampaignBlock::default(),
        rank_points_to_add: 0,
    })
}

/// Every live object's own values (not its modules') changed; a removed
/// object's slot is not listed and stays.
fn scramble_objects(list: &mut ObjectList) {
    for o in list.objects.iter_mut().filter(|o| o.id != 0) {
        o.position = [1.0, 2.0, 3.0];
        o.orientation = 0.5;
        o.rotation = None;
        o.status = 0;
        o.name = b"scrambled".to_vec();
        o.script_status = 0;
        o.effectively_dead = !o.effectively_dead;
        o.captured = !o.captured;
        o.off_map = !o.off_map;
        o.experience = -3;
        o.veterancy_level = 0;
        o.experience_sink = 12345;
        o.experience_scalar = 7.0;
        o.disabled_mask = 0;
        o.disabled_till_frame = Default::default();
        o.producer = 999;
        o.builder = 998;
        o.contained_by = None;
        o.contained_by_frame = 77;
        o.construction_percent = 33.0;
        o.upgrades_completed = 0;
        o.original_team_name.clear();
        o.vision_range = 1.0;
        o.shroud_clearing_range = 1.0;
        o.shroud_range = 1.0;
        o.vision_spied_by = Default::default();
        o.vision_spied_mask = 0;
        o.sightings = Default::default();
        o.trigger_info.clear();
        o.entered_or_exited_frame = 5;
        o.i_pos = [-1, -1];
        o.is_selectable = !o.is_selectable;
        o.safe_occlusion_frame = 4;
        o.formation_offset = [9.0, 9.0];
        o.sole_healing_benefactor = 3;
        o.sole_healing_benefactor_expiration_frame = 3;
        o.weapon_set_flags = 0;
        o.weapon_bonus_condition = 0;
        o.last_weapon_condition = [7; 3];
        o.command_set_override = b"x".to_vec();
        o.is_receiving_difficulty_bonus = !o.is_receiving_difficulty_bonus;
        o.time_and_weather = 0;
        o.module_conditions = 0;
        o.defection_detection_end = 1;
        o.weapon_set.current = 2;
        o.weapon_set.firing_tracker = Default::default();
        for w in o.weapon_set.weapons.iter_mut().flatten() {
            w.ammo_in_clip = -1;
            w.when_we_can_fire_again = 1;
            w.last_fire_frame = 1;
            w.max_shot_count = 1;
            w.scatter_targets_unused.clear();
            w.leech_range_active = !w.leech_range_active;
        }
    }
}

/// Every value `CHUNK_Players` and `CHUNK_IronDunesPlayers` hold changed
/// for each player in use, as a bare game would have them or worse.
fn scramble_players(players: &mut iron_dunes_logic::player::PlayerList) {
    players.single_alliance_remaining = !players.single_alliance_remaining;
    players.end_frame = 12345;
    players.is_defeated = [true; iron_dunes_logic::player::MAX_PLAYER_COUNT];
    players.local_player_defeated = !players.local_player_defeated;
    for p in players.players.iter_mut().take(players.player_count) {
        p.money = 7;
        p.upgrades.clear();
        p.upgrades_in_progress = 0;
        p.upgrades_completed = 0;
        p.is_preorder = !p.is_preorder;
        p.sciences_disabled.clear();
        p.sciences_hidden.clear();
        p.sciences.clear();
        p.radar_count = -3;
        p.is_player_dead = !p.is_player_dead;
        p.disable_proof_radar_count = -4;
        p.radar_disabled = !p.radar_disabled;
        p.power_sabotaged_till_frame = 1;
        p.team_prototypes.clear();
        p.build_list.clear();
        p.supply_warehouses.clear();
        p.supply_centers.clear();
        if let Some(t) = p.tunnel_system.as_mut() {
            t.tunnel_ids.clear();
            t.contained.clear();
            t.cur_nemesis = 5;
            t.nemesis_timestamp = 6;
        }
        p.default_team = None;
        p.rank_level = -1;
        p.skill_points = -1;
        p.science_purchase_points = -1;
        p.level_up = -1;
        p.level_down = -1;
        p.relations.clear();
        p.team_relations.clear();
        p.can_build_units = !p.can_build_units;
        p.can_build_base = !p.can_build_base;
        p.observer = !p.observer;
        p.skill_points_modifier = 3.0;
        p.list_in_score_screen = !p.list_in_score_screen;
        p.attacked_by.clear();
        p.cash_bounty_percent = 9.0;
        p.money_earned = -9;
        p.score_keeper = iron_dunes_logic::score_keeper::ScoreKeeper::new(15);
        p.kind_of_production_cost_changes.clear();
        p.special_power_ready_timers.clear();
        p.battle_plan_bonuses = match p.battle_plan_bonuses {
            Some(_) => None,
            None => Some(Default::default()),
        };
        p.bombard_battle_plans = -2;
        p.hold_the_line_battle_plans = -2;
        p.search_and_destroy_battle_plans = -2;
        p.units_should_hunt = !p.units_should_hunt;
        p.attacked_frame = 3;
        p.current_enemy = Some(15);
        p.retaliation_mode_enabled = !p.retaliation_mode_enabled;
        p.supply_source_attack_check_frame = 8;
        p.attacked_supply_center = 9;
        p.energy_production = -1;
        p.energy_consumption = -1;
        p.handicap = [[2.0; 2]; 2];
        if let Some(ai) = p.ai.as_mut() {
            *ai = iron_dunes_logic::ai_player::AiPlayer::new(ai.kind);
            ai.difficulty = 7;
            ai.team_seconds = Some(99);
            ai.skillset_selector = Some(9);
            ai.frame_to_check_enemy = 1;
            ai.repair_dozer_origin = [5.0; 3];
            ai.structures_to_repair = vec![1, 2];
        }
    }
}

/// Every value of the script engine's that the snapshot carries changed:
/// the sides' active flags and evaluation frames, the counters, flags,
/// attack sets, named objects, sequential scripts, lists and caches. The
/// scripts themselves and the client's hooks stay.
fn scramble_scripts(list: &mut ObjectList) {
    list.frame_object_count_changed = 0;
    list.team_generic_scripts.clear();
    let Some(e) = list.scripts.as_mut() else {
        return;
    };
    for side in &mut e.sides {
        for g in &mut side.groups {
            g.active = !g.active;
        }
        let groups = side.groups.iter_mut().flat_map(|g| g.scripts.iter_mut());
        for s in side.scripts.iter_mut().chain(groups) {
            s.active = !s.active;
            s.frame_to_evaluate = 12345;
            s.condition_team_name = b"scrambled".to_vec();
        }
    }
    for c in &mut e.counters {
        c.value = -99;
        c.is_countdown_timer = !c.is_countdown_timer;
    }
    e.counters.push(Default::default());
    e.counter_at.clear();
    for f in &mut e.flags {
        f.1 = !f.1;
    }
    e.flag_at.clear();
    e.end_game_timer = 9;
    e.first_update = !e.first_update;
    e.current_player = Some(7);
    e.condition_team = None;
    e.calling_team = None;
    e.calling_object = None;
    e.condition_object = None;
    e.named.clear();
    e.object_counts.clear();
    e.sequential_scripts.clear();
    e.freeze_by_script = !e.freeze_by_script;
    e.victorious = Some(false);
    e.attack_infos.truncate(1);
    e.attack_infos[0].default_priority = 77;
    e.choose_victim_always_uses_normal = !e.choose_victim_always_uses_normal;
    e.triggered_special_powers.clear();
    e.midway_special_powers.clear();
    e.finished_special_powers.clear();
    e.acquired_sciences.clear();
    e.completed_upgrades.clear();
    e.named_reveals.clear();
    e.topple_directions.clear();
    e.objects_should_receive_difficulty_bonus = !e.objects_should_receive_difficulty_bonus;
    e.global_difficulty = 5;
    e.object_type_lists.clear();
    e.side_players.clear();
    e.challenge = !e.challenge;
    e.player_params.clear();
    e.condition_caches.clear();
    e.power_ready_frames.clear();
    e.transport_statuses.clear();
}

/// Where two debug renderings first differ, with some of each around it.
fn first_debug_difference(a: &str, b: &str) -> (String, String) {
    let at = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(0);
    let around = |s: &str| {
        let (mut lo, mut hi) = (at.saturating_sub(300).min(s.len()), (at + 100).min(s.len()));
        while !s.is_char_boundary(lo) {
            lo -= 1;
        }
        while !s.is_char_boundary(hi) {
            hi += 1;
        }
        s[lo..hi].to_owned()
    };
    (around(a), around(b))
}

/// Saves the block, scrambles every value it holds, loads it back and
/// checks that the list is as it was and that saving again gives the same
/// bytes.
fn reload_block(frame: &mut LiveFrame<'_, '_>) -> io::Result<(usize, BTreeSet<Vec<u8>>)> {
    let (saved, missing) = save_block(frame)?;
    let caves = frame.list.cave_trackers.len();
    let before = frame.list.clone();
    let teams_before = frame.ctx.teams.clone();
    let players_before = frame.ctx.players.clone();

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
    if let Some(e) = &list.scripts {
        eprintln!(
            "scripts at the save: {} counters, {} flags, {} named, {} sequential, {} attack sets, {} caches",
            e.counters.len(),
            e.flags.len(),
            e.named.len(),
            e.sequential_scripts.len(),
            e.attack_infos.len(),
            e.condition_caches.len() + e.player_params.len() + e.power_ready_frames.len()
        );
    }
    scramble_objects(list);
    list.reset_selections();
    scramble_players(frame.ctx.players);
    scramble_scripts(list);
    for team in &mut frame.ctx.teams.teams {
        team.members.clear();
    }

    let mut state = GameState {
        list: frame.list,
        ctx: frame.ctx,
        triggers: frame.triggers,
        waypoints: frame.waypoints,
        campaign: &mut CampaignBlock::default(),
        rank_points_to_add: -1,
    };
    let report = snapshot::load(&mut state, &saved)?;
    assert_eq!(report.missing, missing);
    assert!(report.skipped.is_empty());
    assert_eq!(state.rank_points_to_add, 0);

    if before.scripts != frame.list.scripts {
        let (a, b) = first_debug_difference(
            &format!("{:?}", before.scripts),
            &format!("{:?}", frame.list.scripts),
        );
        panic!("the scripts differ after the load:\nwas  ...{a}\nnow  ...{b}");
    }
    assert_eq!(
        before.team_generic_scripts, frame.list.team_generic_scripts,
        "the teams' generic scripts differ after the load"
    );
    assert_eq!(
        before.frame_object_count_changed, frame.list.frame_object_count_changed,
        "the object count frame differs after the load"
    );
    if let Some(i) = (0..before.objects.len()).find(|&i| before.objects[i] != frame.list.objects[i])
    {
        let (a, b) = (
            format!("{:?}", before.objects[i]),
            format!("{:?}", frame.list.objects[i]),
        );
        let at = a
            .bytes()
            .zip(b.bytes())
            .position(|(x, y)| x != y)
            .unwrap_or(0);
        let from = at.saturating_sub(200);
        panic!(
            "object {i} differs after the load:\nwas  ...{}\nnow  ...{}",
            &a[from..(at + 200).min(a.len())],
            &b[from..(at + 200).min(b.len())]
        );
    }
    if before != *frame.list {
        let (a, b) = (format!("{before:?}"), format!("{:?}", frame.list));
        let at = a
            .bytes()
            .zip(b.bytes())
            .position(|(x, y)| x != y)
            .unwrap_or(0);
        let from = at.saturating_sub(300);
        let field = a[..at]
            .rfind(": ")
            .map_or(0, |i| a[..i].rfind(", ").unwrap_or(0));
        panic!(
            "the list differs after the load near {}:\nwas  ...{}\nnow  ...{}",
            &a[field..(field + 60).min(a.len())],
            &a[from..(at + 100).min(a.len())],
            &b[from..(at + 100).min(b.len())]
        );
    }
    if teams_before != *frame.ctx.teams {
        let (a, b) = (
            format!("{teams_before:?}"),
            format!("{:?}", frame.ctx.teams),
        );
        let at = a
            .bytes()
            .zip(b.bytes())
            .position(|(x, y)| x != y)
            .unwrap_or(0);
        let from = at.saturating_sub(300);
        panic!(
            "the teams differ after the load:\nwas  ...{}\nnow  ...{}",
            &a[from..(at + 100).min(a.len())],
            &b[from..(at + 100).min(b.len())]
        );
    }
    if players_before != *frame.ctx.players {
        let (a, b) = (
            format!("{players_before:?}"),
            format!("{:?}", frame.ctx.players),
        );
        let at = a
            .bytes()
            .zip(b.bytes())
            .position(|(x, y)| x != y)
            .unwrap_or(0);
        let from = at.saturating_sub(300);
        panic!(
            "the players differ after the load:\nwas  ...{}\nnow  ...{}",
            &a[from..(at + 100).min(a.len())],
            &b[from..(at + 100).min(b.len())]
        );
    }
    assert_eq!(
        save_block(frame)?.0,
        saved,
        "the loaded block saves the same"
    );
    Ok((caves, missing))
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

/// `IRON_DUNES_XFER_SKIRMISH` as `human,computer,seed` (for example
/// `FactionChina,FactionAmericaAirForceGeneral,5`) picks other armies.
fn skirmish_seats() -> (String, String, u32) {
    let spec = std::env::var("IRON_DUNES_XFER_SKIRMISH").unwrap_or_default();
    let mut parts = spec.split(',').map(str::trim);
    let human = parts
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("FactionAmerica");
    let computer = parts.next().unwrap_or("FactionGLA");
    let seed = parts.next().and_then(|s| s.parse().ok()).unwrap_or(11);
    (human.to_owned(), computer.to_owned(), seed)
}

#[test]
fn a_skirmish_reloads_its_game_logic_block() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let (human, computer, seed) = skirmish_seats();
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            map: Some("Tournament Desert".to_owned()),
            seed,
            start_frame: 0,
            frames: FRAMES,
        },
        human: Seat {
            faction: human,
            difficulty: None,
        },
        computer: Seat {
            faction: computer,
            difficulty: Some(2),
        },
    };
    let run = |reload: bool| -> io::Result<(Vec<(u32, u32)>, usize)> {
        let mut bot = Bot::new(BotConfig::for_difficulty(1));
        let mut crcs = Vec::new();
        let mut caves = 0;
        run_skirmish(&paths, &options, |frame| {
            let at = frame.ctx.frame;
            if reload && at == SAVE {
                let (c, missing) = reload_block(frame)?;
                caves = c;
                eprintln!("module classes without an xfer: {}", missing.len());
                for class in &missing {
                    eprintln!("  {}", String::from_utf8_lossy(class));
                }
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

/// A campaign mission, whose scripts keep far more state than a
/// skirmish's: GLA's first, its block reloaded mid-mission.
#[test]
fn a_campaign_mission_reloads_its_game_logic_block() -> io::Result<()> {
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
    let run = |reload: bool| -> io::Result<Vec<(u32, u32)>> {
        let mut crcs = Vec::new();
        let summary = run_campaign_game(&paths, &game, |frame| {
            let at = frame.ctx.frame;
            if reload && at == SAVE {
                let (_, missing) = reload_block(frame)?;
                eprintln!("module classes without an xfer: {}", missing.len());
            }
            if at >= FRAMES {
                return Ok(false);
            }
            crcs.push((at, crc(frame.list, frame.ctx)));
            Ok(true)
        })?;
        assert_eq!(summary.stop.map(|(f, e)| format!("{f}: {e}")), None);
        Ok(crcs)
    };
    let straight = run(false)?;
    let reloaded = run(true)?;
    assert_eq!(straight.len() as u32, FRAMES);
    assert_eq!(first_difference(&straight, &reloaded), None);
    Ok(())
}
