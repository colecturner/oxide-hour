// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CHUNK_GameLogic`'s own values survive a save and a load: a game whose
//! block is saved mid-game, its values then scrambled and the block loaded
//! back, runs on with the same logic CRC every frame as the game left alone,
//! for a bot skirmish against a GLA computer and for a corpus replay.
//!
//! The game that loads is the same game at the same frame, each value
//! scrambled first, or another game of the same seats some frames later or
//! earlier, its objects not the saved game's. Module classes without an
//! xfer yet are listed.

use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::snapshot::{self, GameState};
use oxide_hour_tools::bot::{Bot, BotConfig};
use oxide_hour_tools::headless::{
    run_campaign_game, run_skirmish, CampaignGame, InstallPaths, LiveFrame, ScenarioOptions, Seat,
    SkirmishOptions,
};
use oxide_hour_tools::logic_snapshot::LogicSnapshot;
use oxide_hour_tools::replay::{run_replay_file, LiveSeat, ReplayOptions};
use oxide_hour_tools::save_game::CampaignBlock;
use std::collections::BTreeSet;
use std::fmt::Debug;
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
    list.rider_candidates = Default::default();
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
fn scramble_players(players: &mut oxide_hour_logic::player::PlayerList) {
    players.single_alliance_remaining = !players.single_alliance_remaining;
    players.end_frame = 12345;
    players.is_defeated = [true; oxide_hour_logic::player::MAX_PLAYER_COUNT];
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
        p.score_keeper = oxide_hour_logic::score_keeper::ScoreKeeper::new(15);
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
            *ai = oxide_hour_logic::ai_player::AiPlayer::new(ai.kind);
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

/// `s[from..to]`, each end moved back to a character's start.
fn cut(s: &str, from: usize, to: usize) -> &str {
    let back = |mut i: usize| {
        i = i.min(s.len());
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    &s[back(from)..back(to)]
}

/// Where the two differ, with the field and the text around it.
fn difference<T: Debug + PartialEq>(what: &str, was: &T, now: &T) -> Option<String> {
    if was == now {
        return None;
    }
    let (a, b) = (format!("{was:?}"), format!("{now:?}"));
    let at = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let field = cut(&a, 0, at)
        .rfind(": ")
        .map_or(0, |i| a[..i].rfind([',', '{', '(']).map_or(0, |j| j + 1));
    Some(format!(
        "{what} differ after the load near {}:\nwas  ...{}\nnow  ...{}",
        cut(&a, field, field + 60),
        cut(&a, at.saturating_sub(200), at + 100),
        cut(&b, at.saturating_sub(200), at + 100)
    ))
}

/// A hash map's entries in key order: its own order is no part of the game.
fn sorted<K: Ord, V>(m: &std::collections::HashMap<K, V>) -> Vec<(&K, &V)> {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| a.0.cmp(b.0));
    v
}

/// An address-keyed cache's entries by each address's place in `at`.
fn place<'a, V>(
    m: &'a std::collections::HashMap<usize, V>,
    at: &[usize],
) -> Vec<(Option<usize>, &'a V)> {
    let mut v: Vec<_> = m
        .iter()
        .map(|(k, v)| (at.iter().position(|a| a == k), v))
        .collect();
    v.sort_by_key(|e| e.0);
    v
}

/// The script engines' differences, field by field, its hash maps in key
/// order; the client's hooks are left out.
fn script_differences(
    was: &oxide_hour_logic::script_engine::ScriptEngine,
    now: &oxide_hour_logic::script_engine::ScriptEngine,
) -> Vec<String> {
    let mut d = Vec::new();
    macro_rules! plain {
        ($($f:ident),*) => {$(
            d.extend(difference(concat!("the scripts' ", stringify!($f)), &was.$f, &now.$f));
        )*};
    }
    macro_rules! map {
        ($($f:ident),*) => {$(
            d.extend(difference(
                concat!("the scripts' ", stringify!($f)),
                &sorted(&was.$f),
                &sorted(&now.$f),
            ));
        )*};
    }
    plain!(
        sides,
        counters,
        flags,
        end_game_timer,
        first_update,
        current_player,
        side_players,
        challenge,
        condition_team,
        calling_team,
        calling_object,
        sequential_scripts,
        condition_object,
        freeze_by_script,
        victorious,
        attack_infos,
        choose_victim_always_uses_normal,
        triggered_special_powers,
        midway_special_powers,
        finished_special_powers,
        acquired_sciences,
        completed_upgrades,
        named_reveals,
        objects_should_receive_difficulty_bonus,
        global_difficulty
    );
    map!(
        counter_at,
        flag_at,
        named,
        object_counts,
        topple_directions,
        object_type_lists,
        transport_statuses
    );
    // The caches keyed by a condition's or parameter's address, by its
    // place in the scripts: each game's scripts are its own.
    let (at_was, at_now) = (
        oxide_hour_logic::script_xfer::script_addresses(was),
        oxide_hour_logic::script_xfer::script_addresses(now),
    );
    macro_rules! by_place {
        ($($f:ident),*) => {$(
            d.extend(difference(
                concat!("the scripts' ", stringify!($f)),
                &place(&was.$f, &at_was),
                &place(&now.$f, &at_now),
            ));
        )*};
    }
    by_place!(power_ready_frames, player_params, condition_caches);
    d
}

/// The game after the load is the game that saved: each object in its
/// slot (a removed object's slot is none) with each of its modules, the
/// list's other values, the teams and the players. Every difference is
/// reported, once for each kind of module.
fn check_loaded(
    before: &ObjectList,
    teams: &oxide_hour_logic::team::TeamFactory,
    players: &oxide_hour_logic::player::PlayerList,
    frame: &LiveFrame<'_, '_>,
) {
    let list = &*frame.list;
    let ctx = &*frame.ctx;
    assert_eq!(before.objects.len(), list.objects.len(), "the list's slots");
    // The rider index is derived, so the list comparison below skips it,
    // but a walk over a container's riders must still find each loaded one.
    let mut riders = 0;
    for (i, o) in list.objects.iter().enumerate() {
        if let Some(container) = o.contained_by.filter(|_| o.id != 0) {
            riders += 1;
            assert!(
                list.riders_of(container).contains(&i),
                "object {} rides slot {container}, which does not list it",
                o.id
            );
        }
    }
    eprintln!("{riders} loaded riders found by their containers");
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, (was, now)) in before.objects.iter().zip(&list.objects).enumerate() {
        assert_eq!(was.id, now.id, "slot {i}'s object");
        if was.id == 0 {
            continue;
        }
        if was.modules.len() != now.modules.len() {
            found.push(format!("object {} has other modules", was.id));
            continue;
        }
        for (m, (a, b)) in was.modules.iter().zip(&now.modules).enumerate() {
            let class =
                String::from_utf8_lossy(oxide_hour_logic::object_xfer::module_class(was, m, ctx))
                    .into_owned();
            if let Some(d) = difference(&format!("object {}'s {class}", was.id), a, b) {
                if seen.insert(class) {
                    found.push(d);
                }
            }
        }
        let bare = |o: &oxide_hour_logic::object::Object| {
            let mut o = o.clone();
            o.modules.clear();
            o
        };
        if let Some(d) = difference(&format!("object {}", was.id), &bare(was), &bare(now)) {
            if seen.insert(format!("object {}", d.split(" near ").nth(1).unwrap_or(""))) {
                found.push(d);
            }
        }
    }
    let without_objects = |l: &ObjectList| {
        let mut l = l.clone();
        l.objects.clear();
        l.scripts = None;
        l
    };
    if let (Some(a), Some(b)) = (&before.scripts, &list.scripts) {
        found.extend(script_differences(a, b));
    } else if before.scripts.is_some() != list.scripts.is_some() {
        found.push("the script engine came or went".to_owned());
    }
    found.extend(difference(
        "the list",
        &without_objects(before),
        &without_objects(list),
    ));
    found.extend(difference("the teams", teams, &*frame.ctx.teams));
    // Retail does not save the academy stats: its load starts a new game,
    // whose `Player::init` resets them. Each loaded player's must be the
    // reset ones; the rest of the players must be the saved game's.
    for p in &frame.ctx.players.players {
        found.extend(difference(
            &format!("player {}'s academy stats", p.index),
            &oxide_hour_logic::academy::AcademyStats::new(&p.base_side),
            &p.academy,
        ));
    }
    let mut saved_players = players.clone();
    for (was, now) in saved_players
        .players
        .iter_mut()
        .zip(&frame.ctx.players.players)
    {
        was.academy = now.academy.clone();
    }
    found.extend(difference(
        "the players",
        &saved_players,
        &*frame.ctx.players,
    ));
    assert!(found.is_empty(), "{}", found.join("\n\n"));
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

    check_loaded(&before, &teams_before, &players_before, frame);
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

/// `OXIDE_HOUR_XFER_SKIRMISH` as `human,computer,seed` (for example
/// `FactionChina,FactionAmericaAirForceGeneral,5`) picks other armies.
fn skirmish_seats() -> (String, String, u32) {
    let spec = oxide_hour_core::env::var("OXIDE_HOUR_XFER_SKIRMISH").unwrap_or_default();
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
    let corpus = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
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
    let replay = oxide_hour_formats::replay::parse_replay_strict(&bytes)?;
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

/// What the game that saved had at the save, for another game to load.
struct Saved {
    bytes: Vec<u8>,
    missing: BTreeSet<Vec<u8>>,
    list: ObjectList,
    teams: oxide_hour_logic::team::TeamFactory,
    players: oxide_hour_logic::player::PlayerList,
    random: oxide_hour_core::random::Random,
    names: Vec<(u32, Vec<u8>, u32)>,
    bot: Bot,
}

/// Loads the save into another game and checks that it is the game that
/// saved, down to the random stream and the name keys.
fn load_saved(frame: &mut LiveFrame<'_, '_>, saved: &Saved) -> io::Result<()> {
    let mut state = GameState {
        list: frame.list,
        ctx: frame.ctx,
        triggers: frame.triggers,
        waypoints: frame.waypoints,
        campaign: &mut CampaignBlock::default(),
        rank_points_to_add: -1,
    };
    let report = snapshot::load(&mut state, &saved.bytes)?;
    assert_eq!(report.missing, saved.missing);
    assert!(report.skipped.is_empty());
    assert_eq!(state.rank_points_to_add, 0);
    assert_eq!(frame.ctx.frame, SAVE);
    check_loaded(&saved.list, &saved.teams, &saved.players, frame);
    assert_eq!(*frame.ctx.random, saved.random, "the random stream");
    assert!(
        frame.ctx.name_keys.entries() == saved.names,
        "the name keys differ after the load"
    );
    assert_eq!(
        save_block(frame)?.0,
        saved.bytes,
        "the loaded game saves the same"
    );
    Ok(())
}

/// A skirmish's snapshot loads into another game of the same seats, run
/// to `SAVE + 700` (its objects then not the saved game's: some made
/// since, some gone) and to `SAVE - 500` (some not made yet), and each
/// goes on with the saved game's logic CRC every frame. The bot driving
/// the human seat goes on from its state at the save too.
#[test]
fn a_skirmish_loads_into_another_game() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let (human, computer, seed) = skirmish_seats();
    let options = |frames| SkirmishOptions {
        scenario: ScenarioOptions {
            map: Some("Tournament Desert".to_owned()),
            seed,
            start_frame: 0,
            frames,
        },
        human: Seat {
            faction: human.clone(),
            difficulty: None,
        },
        computer: Seat {
            faction: computer.clone(),
            difficulty: Some(2),
        },
    };
    let mut straight = Vec::new();
    let mut saved = None;
    {
        let mut bot = Bot::new(BotConfig::for_difficulty(1));
        run_skirmish(&paths, &options(FRAMES), |frame| {
            let at = frame.ctx.frame;
            if at == SAVE {
                let (bytes, missing) = save_block(frame)?;
                saved = Some(Saved {
                    bytes,
                    missing,
                    list: frame.list.clone(),
                    teams: frame.ctx.teams.clone(),
                    players: frame.ctx.players.clone(),
                    random: frame.ctx.random.clone(),
                    names: frame.ctx.name_keys.entries(),
                    bot: bot.clone(),
                });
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
    }
    let saved = saved.expect("the game reached the save");
    eprintln!(
        "saved {} objects in {} slots, {} bytes",
        saved.list.iter_list().count(),
        saved.list.objects.len(),
        saved.bytes.len()
    );
    for load_at in [SAVE + 700, SAVE - 500] {
        let mut bot = Bot::new(BotConfig::for_difficulty(1));
        let mut loaded = Vec::new();
        let mut done = false;
        run_skirmish(&paths, &options(FRAMES + 700), |frame| {
            if !done && frame.ctx.frame == load_at {
                eprintln!(
                    "loading into frame {load_at}: {} objects in {} slots",
                    frame.list.iter_list().count(),
                    frame.list.objects.len()
                );
                if load_at > SAVE {
                    load_saved(frame, &saved)?;
                } else {
                    // Through the LAN recovery's adapter: a bad snapshot
                    // leaves the game as it was, and the real one gives
                    // the saved game's CRC before the frame runs.
                    let mut live = LogicSnapshot {
                        list: frame.list,
                        ctx: frame.ctx,
                        triggers: frame.triggers,
                        waypoints: frame.waypoints,
                        ai_overrides: &[],
                        ai_base: None,
                        kaiju: None,
                    };
                    let crc_before = live.crc();
                    let mut bad = saved.bytes.clone();
                    bad.truncate(bad.len() / 2);
                    assert!(live.restore(SAVE, &bad).is_err());
                    assert_eq!(live.crc(), crc_before, "a failed restore changed the game");
                    assert!(live.restore(SAVE + 1, &saved.bytes).is_err());
                    assert_eq!(
                        live.crc(),
                        crc_before,
                        "a wrong-frame restore changed the game"
                    );
                    live.restore(SAVE, &saved.bytes)?;
                    assert_eq!(live.crc(), straight[0].1, "the restored game's CRC");
                    assert_eq!(
                        live.capture(SAVE),
                        saved.bytes,
                        "the restored game captures the same"
                    );
                }
                bot = saved.bot.clone();
                done = true;
            }
            let at = frame.ctx.frame;
            if at >= FRAMES {
                return Ok(false);
            }
            if done {
                loaded.push((at, crc(frame.list, frame.ctx)));
            }
            bot.think(frame)?;
            Ok(true)
        })?;
        assert!(done, "the game reached frame {load_at}");
        assert_eq!(loaded.len(), straight.len());
        assert_eq!(
            first_difference(&straight, &loaded),
            None,
            "loaded into frame {load_at}"
        );
    }
    Ok(())
}
