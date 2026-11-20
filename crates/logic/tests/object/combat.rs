//! Finding and fighting victims: mood target searches, turning to fire, shells,
//! missiles and streams, countermeasures, stealth and detection, experience,
//! booby traps, disarming, disguise, subdual and bonus weapons.

use super::*;

#[test]
fn a_booby_trap_rides_on_its_victim_and_goes_off_for_enemies_and_at_death() {
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::sticky_bomb::{check_and_detonate, set_boobytrapped};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let truck_template = data.things.find_index(b"TroopTruck").unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    let enemy = ctx.players.players[0].default_team;
    let trapped_bit = iron_dunes_data::weapon::OBJECT_STATUS_NAMES
        .iter()
        .position(|&name| name == "BOOBY_TRAPPED")
        .unwrap();
    let booby_trapped: u128 = 1 << trapped_bit;
    let truck = new_object(&mut list, &mut ctx, truck_template, mine, 0).unwrap();
    let friend = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let foe = new_object(&mut list, &mut ctx, trooper, enemy, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, trooper, enemy, 0).unwrap();
    set_position(&mut list, &ctx, truck, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, friend, [205.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, foe, [195.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, far, [250.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let before = list.objects.len();
    set_boobytrapped(&mut list, &mut ctx, b"MineCharge", truck).unwrap();
    let bomb = before;
    assert_eq!(list.objects[bomb].producer, list.objects[truck].id);
    assert_ne!(list.objects[truck].status & booby_trapped, 0);
    // It rides on what can move.
    set_position(&mut list, &ctx, truck, [210.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    // Woken on this frame, it first runs on the next.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let [x, y, z] = list.objects[truck].position;
    assert!(x > 205.0);
    assert_eq!(list.objects[bomb].position, [x, y, z + 5.0]);
    // A friend does not set it off; anyone else does, hurting by distance.
    let health = |list: &ObjectList, o: usize| {
        list.objects[o]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                iron_dunes_logic::module::ModuleState::ActiveBody(b) => Some(b.current_health),
                _ => None,
            })
            .unwrap()
    };
    let full = health(&list, far);
    assert!(!check_and_detonate(&mut list, &mut ctx, truck, Some(friend)).unwrap());
    assert_eq!(health(&list, foe), full);
    assert!(check_and_detonate(&mut list, &mut ctx, truck, Some(foe)).unwrap());
    assert_eq!(list.objects[truck].status & booby_trapped, 0);
    assert!(list.objects[bomb].effectively_dead);
    assert!(health(&list, foe) < full);
    assert_eq!(full - health(&list, foe), 7.0);
    assert_eq!(full - health(&list, far), 3.0);
    // Nothing is left to go off.
    assert!(!check_and_detonate(&mut list, &mut ctx, truck, Some(foe)).unwrap());
    // Another goes off as its victim dies.
    let before = list.objects.len();
    set_boobytrapped(&mut list, &mut ctx, b"MineCharge", truck).unwrap();
    let second = before;
    let other = new_object(&mut list, &mut ctx, truck_template, mine, 0).unwrap();
    set_position(&mut list, &ctx, other, [340.0, 340.0, 0.0]).unwrap();
    let stuck = list.objects.len();
    set_boobytrapped(&mut list, &mut ctx, b"StuckCharge", other).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, truck, &info).unwrap();
    assert!(list.objects[second].effectively_dead);
    // A charge that is no trap just goes with what it was on.
    attempt_damage(&mut list, &mut ctx, other, &info).unwrap();
    assert!(!list.objects[stuck].effectively_dead);
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_ne!(
        list.objects[stuck].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
        0
    );
}

/// Stands `unit` of the player, with the given type, near an enemy `other`
/// `distance` away, and runs 50 frames: the unit's next mood check and how
/// the frames went.
fn look_for_a_mood_target(
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
) -> (u32, bool, std::io::Result<()>) {
    let (next, offset, result, _) = run_a_mood_search(unit, player_type, other, distance, true);
    (next, offset, result)
}

/// Runs 50 frames, or until an attack starts if `stop_at_attack` (an error
/// saying so), and gives the enemy's health and whether it died too.
fn run_a_mood_search(
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
    stop_at_attack: bool,
) -> (u32, bool, std::io::Result<()>, (f32, bool)) {
    run_a_mood_search_for(50, None, unit, player_type, other, distance, stop_at_attack)
}

#[allow(clippy::too_many_arguments)]
fn run_a_mood_search_for(
    frames: u32,
    attitude: Option<i32>,
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
    stop_at_attack: bool,
) -> (u32, bool, std::io::Result<()>, (f32, bool)) {
    run_a_scored_mood_search(
        frames,
        attitude,
        unit,
        player_type,
        other,
        distance,
        stop_at_attack,
        false,
    )
    .0
}

/// [`run_a_mood_search_for`], the enemy perhaps of a playable side, with the
/// unit's experience and level and its player's skill points.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn run_a_scored_mood_search(
    frames: u32,
    attitude: Option<i32>,
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
    stop_at_attack: bool,
    playable_enemy: bool,
) -> (
    (u32, bool, std::io::Result<()>, (f32, bool)),
    (i32, usize, i32),
) {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, ModuleState};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1].player_type = player_type;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    if playable_enemy {
        players.players[0].template = players.players[1].template;
    }
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let template = data.things.find_index(unit).unwrap();
    let picket = new_object(&mut list, &mut ctx, template, mine, 0).unwrap();
    if other == b"FlaredTarget" {
        let boost = ctx.upgrades.find(b"Upgrade_Boost", ctx.name_keys).unwrap();
        ctx.players.players[0].upgrades_completed |=
            iron_dunes_logic::upgrade::template_mask(boost);
    }
    let template = data.things.find_index(other).unwrap();
    let enemy = new_object(&mut list, &mut ctx, template, theirs, 0).unwrap();
    let at = [100.0 + distance, 100.0, 0.0];
    iron_dunes_logic::object::set_position(&mut list, &ctx, picket, [100.0, 100.0, 0.0]).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, enemy, at).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, picket).unwrap();
    if let Some(attitude) = attitude {
        let ModuleState::Ai(state) = &mut list.objects[picket].modules[module].state else {
            unreachable!();
        };
        state.attitude = attitude;
    }
    let mut result = Ok(());
    for _ in 0..frames {
        result = update_objects(&mut list, &mut ctx);
        if result.is_err() {
            break;
        }
        let ModuleState::Ai(state) = &list.objects[picket].modules[module].state else {
            unreachable!();
        };
        let machine = state.machine.as_ref().unwrap();
        if stop_at_attack && matches!(machine.state, AiStateId::Attack(_)) {
            result = Err(std::io::Error::other("attacking a mood target"));
            break;
        }
    }
    let ModuleState::Ai(state) = &list.objects[picket].modules[module].state else {
        unreachable!();
    };
    let enemy = &list.objects[enemy];
    (
        (
            state.next_mood_check_time,
            state.randomly_offset_mood_check,
            result,
            (
                iron_dunes_logic::body::health(enemy),
                enemy.effectively_dead,
            ),
        ),
        (
            list.objects[picket].experience,
            list.objects[picket].veterancy_level,
            ctx.players.players[1].skill_points,
        ),
    )
}

#[test]
fn a_networked_shot_asks_its_kind_for_a_locked_burst() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::weapon::WeaponLock;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    // Too far to see the enemy itself, but within the request's range.
    let helper = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, helper, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let mut assisted = None;
    for _ in 0..50 {
        update_objects(&mut list, &mut ctx).unwrap();
        let set = &list.objects[helper].weapon_set;
        if set.lock == WeaponLock::Temporarily {
            assisted = assisted.or(set.weapons[set.current]
                .as_ref()
                .map(|weapon| weapon.max_shot_count));
        }
    }
    assert!(matches!(assisted, Some(1..=3)), "{assisted:?}");
    assert_eq!(list.objects[shooter].weapon_set.lock, WeaponLock::NotLocked);
}

#[test]
fn a_kill_of_a_playable_enemy_brings_experience_and_skill_points() {
    let (outcome, scored) = run_a_scored_mood_search(
        50,
        None,
        b"Rookie",
        iron_dunes_logic::player::PlayerType::Human,
        b"Rookie",
        40.0,
        false,
        true,
    );
    assert!(outcome.2.is_ok(), "{:?}", outcome.2);
    assert!(outcome.3 .1);
    // The victim's value at its level, the skill points being the same.
    // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1.
    assert_eq!(scored, (5, 1, 6));
}

#[test]
fn a_unit_shoots_the_mood_target_it_finds_until_it_dies() {
    use iron_dunes_logic::player::PlayerType;
    // Ten shots of 10 kill it within the 50 frames; the unit is left idle.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"Picket", PlayerType::Human, b"Picket", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
    // Passive to one that cannot reach it: out of its weapon's range, an
    // enemy out of sight is not looked for.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"Picket", PlayerType::Computer, b"Picket", 150.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_turret_turns_to_its_victim_before_it_fires() {
    use iron_dunes_logic::player::PlayerType;
    // Turning at once, it fires as the unit without one does.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"QuickGunTower", PlayerType::Human, b"Picket", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
    // A quarter turn away at a degree a second, no shot in 50 frames.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"SlowGunTower", PlayerType::Human, b"Picket", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_unit_turns_to_its_victim_before_it_fires() {
    use iron_dunes_logic::player::PlayerType;
    for turner in [&b"InPlaceTurner"[..], &b"WideTurner"[..]] {
        // Behind it, the shots wait for the half turn.
        let (.., result, (health, dead)) =
            run_a_mood_search_for(10, None, turner, PlayerType::Human, b"Picket", -40.0, false);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 100.0);
        assert!(!dead);
        let (.., result, (health, dead)) = run_a_mood_search_for(
            300,
            None,
            turner,
            PlayerType::Human,
            b"Picket",
            -40.0,
            false,
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 0.0);
        assert!(dead);
    }
}

#[test]
fn a_shell_flies_to_its_victim_and_hurts_it_on_arrival() {
    use iron_dunes_logic::player::PlayerType;
    // At 5 a frame, 40 away takes the shell some 8 frames; it has not
    // arrived by frame 5, and has by frame 20.
    let (.., result, (health, _)) = run_a_mood_search_for(
        5,
        None,
        b"ShellTank",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    let (.., result, (health, dead)) = run_a_mood_search_for(
        20,
        None,
        b"ShellTank",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 70.0);
    assert!(!dead);
}

#[test]
fn a_missile_flies_to_its_victim_and_hurts_it_on_arrival() {
    use iron_dunes_logic::player::PlayerType;
    for unit in [&b"MissileTank"[..], &b"PlaceMissileTank"[..]] {
        let run = |frames| {
            run_a_mood_search_for(
                frames,
                None,
                unit,
                PlayerType::Human,
                b"ShellTarget",
                40.0,
                false,
            )
        };
        let (.., result, (health, _)) = run(5);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 100.0);
        let (.., result, (health, dead)) = run(40);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 70.0);
        assert!(!dead);
    }
}

#[test]
fn a_missile_diverts_to_a_flare_when_its_victim_has_countermeasures() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, dead)) = run_a_mood_search_for(
        60,
        None,
        b"FlaredMissileTank",
        PlayerType::Human,
        b"FlaredTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_stream_weapon_fires_again_on_its_stream() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, _)) = run_a_mood_search_for(
        40,
        None,
        b"StreamTank",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert!(health < 70.0, "{health}");
}

#[test]
fn a_slow_shot_hurts_its_victim_once_it_has_had_time_to_arrive() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, _)) = run_a_mood_search_for(
        5,
        None,
        b"SlowShooter",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    let (.., result, (health, _)) = run_a_mood_search_for(
        20,
        None,
        b"SlowShooter",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 70.0);
}

#[test]
fn a_stealthed_unit_is_shot_only_once_detected() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, dead)) =
        run_a_mood_search(b"BlindPicket", PlayerType::Human, b"Sneak", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
    let (.., result, (health, dead)) =
        run_a_mood_search(b"DetectingPicket", PlayerType::Human, b"Sneak", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
}

#[test]
fn a_computers_unit_goes_after_a_victim_out_of_its_range() {
    use iron_dunes_logic::player::PlayerType;
    // A computer's unit sees it and walks into range to kill it.
    let (.., result, (health, dead)) = run_a_mood_search_for(
        400,
        Some(0),
        b"Chaser",
        PlayerType::Computer,
        b"Picket",
        110.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
    // A player's unit does not leave its place for what it picks out itself.
    let (.., result, (health, dead)) = run_a_mood_search_for(
        400,
        None,
        b"Chaser",
        PlayerType::Human,
        b"Picket",
        110.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_mood_check_comes_at_the_check_rate_and_finds_no_one_out_of_range() {
    use iron_dunes_logic::player::PlayerType;
    let (next, offset, result) =
        look_for_a_mood_target(b"Picket", PlayerType::Computer, b"Picket", 150.0);
    assert!(result.is_ok(), "{result:?}");
    // The check after the last in 50 frames, every 20 after the first
    // offset by at most half that.
    assert!((50..=80).contains(&next), "{next}");
    assert!(!offset);
}

#[test]
fn a_mood_search_goes_as_far_as_the_units_abilities_and_the_enemys_kind() {
    use iron_dunes_logic::player::PlayerType;
    let judged = "attacking a mood target";
    #[track_caller]
    fn err(result: std::io::Result<()>) -> String {
        result.unwrap_err().to_string()
    }

    // An armed unit reaches an enemy soldier in range.
    let (.., result) = look_for_a_mood_target(b"Picket", PlayerType::Human, b"Picket", 40.0);
    assert_eq!(err(result), judged);
    // Nothing to attack with, nothing to look for.
    let (.., result) = look_for_a_mood_target(b"Pacifist", PlayerType::Human, b"Picket", 40.0);
    assert!(result.is_ok(), "{result:?}");
    // Only a computer player acquires any enemy building.
    let (.., result) = look_for_a_mood_target(b"Picket", PlayerType::Human, b"Outhouse", 40.0);
    assert!(result.is_ok(), "{result:?}");
    let (.., result) = look_for_a_mood_target(b"Picket", PlayerType::Computer, b"Outhouse", 40.0);
    assert_eq!(err(result), judged);
    // A passenger looks as far as its weapon, if its transport lets it (and
    // aims from inside; the bus itself never attacks).
    let (.., result) = look_for_a_mood_target(b"OpenBus", PlayerType::Human, b"Picket", 55.0);
    assert!(result.is_ok(), "{result:?}");
    let (.., result) = look_for_a_mood_target(b"OpenBus", PlayerType::Human, b"Picket", 150.0);
    assert!(result.is_ok(), "{result:?}");
    let (.., result) = look_for_a_mood_target(b"ClosedBus", PlayerType::Human, b"Picket", 55.0);
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn a_hill_blocks_the_line_of_sight_over_the_terrain() {
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let mut data = vec![0; 41 * 41];
    for row in data.chunks_mut(41) {
        row[20] = 100;
    }
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data,
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let (west, east) = ([50.0, 100.0], [350.0, 100.0]);
    let at = |[x, y]: [f32; 2], z: f32| [x, y, z];
    assert!(!terrain.is_clear_line_of_sight(at(west, 10.0), at(east, 10.0)));
    assert!(terrain.is_clear_line_of_sight(at(west, 100.0), at(east, 100.0)));
    assert!(terrain.is_clear_line_of_sight(at(west, 10.0), at([100.0, 100.0], 10.0)));
}

#[test]
fn an_innate_stealth_stealths_after_its_delay_unless_without_a_black_market() {
    let stealth = |list: &ObjectList, made: usize| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
            .unwrap();
        let ModuleState::Stealth {
            stealth_allowed_frame,
            next_black_market_check_frame,
            ..
        } = o.modules[module].state
        else {
            unreachable!()
        };
        let next = schedule(o, module).unwrap().0;
        (
            o.status & (1 << 16) != 0,
            stealth_allowed_frame,
            next_black_market_check_frame,
            next,
        )
    };
    // Allowed from frame 1 (3 frames after it was made), stealthed from
    // then, every frame.
    run_frames(b"Ghost", 10, |list, made, frame| {
        let (stealthed, allowed, _, next) = stealth(list, made);
        assert_eq!((stealthed, allowed), (frame > 3, 3), "frame {frame}");
        assert_eq!(next, frame.max(1));
    })
    .unwrap();
    // Without a black market it unstealths only on the frames it looks
    // for one: frame 1, then after 30 frames and a logic random 0 to 10
    // more (9, then 3); between them the rule does not apply, so it
    // stealths once its delay from the last look has passed.
    run_frames(b"Smuggler", 80, |list, made, frame| {
        let expected = match frame {
            0 | 1 => (false, 3, 0),
            2..=4 => (false, 4, 39),
            5..=40 => (true, 4, 39),
            41..=43 => (false, 43, 72),
            44..=73 => (true, 43, 72),
            74..=76 => (false, 76, 104),
            _ => (true, 76, 104),
        };
        let (stealthed, allowed, check, _) = stealth(list, made);
        assert_eq!((stealthed, allowed, check), expected, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn a_disarming_shot_destroys_a_mine_and_spends_a_round() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let sweeper = data.things.find_index(b"Sweeper").unwrap();
    let field_mine = data.things.find_index(b"ClearableMine").unwrap();
    let shooter = new_object(&mut list, &mut ctx, sweeper, mine, 0).unwrap();
    let target = new_object(&mut list, &mut ctx, field_mine, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        shooter,
        module,
        target,
        1,
        CommandSource::Dozer,
    )
    .unwrap();
    let gone = |list: &ObjectList| {
        list.objects[target].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED != 0
    };
    for _ in 0..100 {
        update_objects(&mut list, &mut ctx).unwrap();
        if gone(&list) {
            break;
        }
    }
    assert!(gone(&list));
    let weapon = list.objects[shooter].weapon_set.weapons[0]
        .as_ref()
        .unwrap();
    assert_eq!(weapon.ammo_in_clip, 4);
    assert_eq!(weapon.last_fire_frame, 0);
}

#[test]
fn a_bomb_truck_told_to_disguise_walks_up_takes_the_look_and_loses_it_when_detected() {
    use iron_dunes_logic::command_button::do_command_button_at_object;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let truck = data.things.find_index(b"BombTruck").unwrap();
    let tank = data.things.find_index(b"DisguisedTankModel").unwrap();
    let unit = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let model = new_object(&mut list, &mut ctx, tank, neutral, 0).unwrap();
    set_position(&mut list, &ctx, unit, [50.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, model, [300.0, 200.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let disguised_bit = iron_dunes_logic::death::status_bit("DISGUISED");
    let look = |list: &ObjectList| {
        list.objects[unit]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::Stealth {
                    disguise_as_template,
                    disguised,
                    enabled,
                    ..
                } => Some((disguise_as_template, disguised, enabled)),
                _ => None,
            })
            .unwrap()
    };
    // The template of the drawable `changeVisualDisguise` bound: what bones
    // and barrels are asked of while the look is on.
    let drawable = |list: &ObjectList| {
        list.objects[unit]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::Stealth {
                    drawable_template, ..
                } => Some(drawable_template),
                _ => None,
            })
            .unwrap()
    };
    let button = data
        .commands
        .find_button(b"Command_DisguiseAsTank")
        .unwrap();
    step(&mut list, &mut ctx);
    assert_eq!(look(&list), (None, false, false));
    assert_eq!(drawable(&list), None);
    do_command_button_at_object(
        &mut list,
        &mut ctx,
        unit,
        button,
        model,
        CommandSource::Script,
    )
    .unwrap();
    // It walks up first: too far to take the look yet.
    step(&mut list, &mut ctx);
    assert_eq!(look(&list).0, None);
    assert!(list.objects[unit].position[0] < 240.0);
    for _ in 0..600 {
        step(&mut list, &mut ctx);
        if look(&list).1 {
            break;
        }
    }
    // Close enough, the look is the tank's, by halfway through the change.
    assert!(list.objects[unit].position[0] > 200.0);
    assert_eq!(look(&list), (Some(tank), true, true));
    assert_ne!(list.objects[unit].status & disguised_bit, 0);
    assert_eq!(drawable(&list), Some(tank));
    for _ in 0..30 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(look(&list), (Some(tank), true, true));
    let cooled = list.objects[unit]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
            _ => None,
        })
        .unwrap();
    assert!(cooled > 0);
    iron_dunes_logic::stealth::mark_as_detected_by_ability(&mut list, &mut ctx, unit).unwrap();
    // The template to look like goes at once (`isDisguised` is false from
    // here), the tank's drawable stays until halfway.
    assert_eq!(look(&list), (None, true, true));
    assert_eq!(drawable(&list), Some(tank));
    // The reveal's new drawable stops the physics, as the disguise's did
    // (`resetDynamicPhysics` in both branches of `changeVisualDisguise`).
    // A yaw rate nothing else touches shows it.
    let yaw_rate = |list: &mut ObjectList| {
        list.objects[unit]
            .modules
            .iter_mut()
            .find_map(|m| match &mut m.state {
                ModuleState::Physics(physics) => Some(&mut physics.yaw_rate),
                _ => None,
            })
            .map(|rate| std::mem::replace(rate, 0.5))
            .unwrap()
    };
    yaw_rate(&mut list);
    for _ in 0..6 {
        step(&mut list, &mut ctx);
    }
    // At halfway the look has come off; at the end, the stealth too.
    assert_eq!(look(&list), (None, false, true));
    assert_eq!(list.objects[unit].status & disguised_bit, 0);
    assert_eq!(drawable(&list), None);
    assert_eq!(yaw_rate(&mut list), 0.0);
    for _ in 0..12 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(look(&list), (None, false, false));
}

#[test]
fn a_weapon_that_kills_its_firer_kills_it() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    let health = iron_dunes_logic::body::health;
    let mut pairs = Vec::new();
    for (name, y) in [(&b"Bomber"[..], 105.0), (&b"Shooter"[..], 305.0)] {
        let thing = data.things.find_index(name).unwrap();
        let firer = new_object(&mut list, &mut ctx, thing, mine, 0).unwrap();
        let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
        set_position(&mut list, &ctx, firer, [105.0, y, 0.0]).unwrap();
        // Straight ahead, as it cannot turn, at the middle of a cell.
        set_position(&mut list, &ctx, enemy, [125.0, y, 0.0]).unwrap();
        pairs.push((firer, enemy));
    }
    partition::update(&mut list, &mut ctx).unwrap();
    for &(firer, enemy) in &pairs {
        let module = list.objects[firer]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        ai_attack_object_with_max_shots(
            &mut list,
            &mut ctx,
            firer,
            module,
            enemy,
            1,
            CommandSource::Script,
        )
        .unwrap();
    }
    for _ in 0..30 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // With a radius, the firer dies among those it hurts; without, it dies
    // instead of hurting its victim.
    let [(bomber, blasted), (shooter, spared)] = pairs[..] else {
        unreachable!()
    };
    assert!(list.objects[bomber].effectively_dead);
    assert_eq!(health(&list.objects[blasted]), 90.0);
    assert!(list.objects[shooter].effectively_dead);
    assert_eq!(health(&list.objects[spared]), 100.0);
}

#[test]
fn subdual_damage_disables_a_unit_until_it_heals_away() {
    use iron_dunes_logic::body::{attempt_damage, health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"Subduable").unwrap();
    let made = new_object(&mut list, &mut ctx, thing, player, 0).unwrap();
    let subdual = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "SUBDUAL_MISSILE")
        .unwrap();
    let subdued = |list: &ObjectList| list.objects[made].disabled_mask & 1 << 10 != 0;
    let damage = |list: &ObjectList| {
        let o = &list.objects[made];
        match &o.modules[o.body.unwrap()].state {
            ModuleState::ActiveBody(body) => body.current_subdual_damage,
            _ => unreachable!(),
        }
    };
    let info = DamageInfo {
        damage_type: subdual,
        death_type: 0,
        source: None,
        amount: 120.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, made, &info).unwrap();
    // Its health is untouched; past its greatest health, it is subdued.
    assert_eq!(health(&list.objects[made]), 100.0);
    assert_eq!(damage(&list), 120.0);
    assert!(subdued(&list));
    attempt_damage(&mut list, &mut ctx, made, &info).unwrap();
    assert_eq!(damage(&list), 150.0);
    // Every third update, 50 heals away; at 100 it is still subdued,
    // below, free again.
    let mut seen = Vec::new();
    for _ in 0..12 {
        update_objects(&mut list, &mut ctx).unwrap();
        seen.push((damage(&list), subdued(&list)));
    }
    assert_eq!(
        seen,
        [
            (150.0, true),
            (150.0, true),
            (150.0, true),
            (100.0, true),
            (100.0, true),
            (100.0, true),
            (50.0, false),
            (50.0, false),
            (50.0, false),
            (0.0, false),
            (0.0, false),
            (0.0, false),
        ]
    );
    assert_eq!(health(&list.objects[made]), 100.0);
}

#[test]
fn a_subdued_missile_is_jammed_and_loses_its_victim() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let tank = data.things.find_index(b"JammableMissileTank").unwrap();
    let target = data.things.find_index(b"ShellTarget").unwrap();
    let missile = data.things.find_index(b"JammableMissile").unwrap();
    let shooter = new_object(&mut list, &mut ctx, tank, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, target, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [105.0, 205.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, victim, [185.0, 205.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        shooter,
        module,
        victim,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let mut fired = None;
    for _ in 0..30 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        fired = (0..list.objects.len()).find(|&o| list.objects[o].template == missile);
        if fired.is_some() {
            break;
        }
    }
    let fired = fired.expect("a missile");
    let jammed = 1u128
        << iron_dunes_data::module::MODEL_CONDITION_NAMES
            .iter()
            .position(|&n| n == "JAMMED")
            .unwrap();
    let subdual = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "SUBDUAL_MISSILE")
        .unwrap();
    let info = DamageInfo {
        damage_type: subdual,
        death_type: 0,
        source: None,
        amount: 150.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, fired, &info).unwrap();
    // Subdued, it shows it, and no longer heads for its victim, but for a
    // place scattered from it.
    let o = &list.objects[fired];
    assert_ne!(o.module_conditions & jammed, 0);
    let ai = last_ai(o);
    let machine = ai.machine.as_ref().unwrap();
    assert_eq!(machine.goal_object, 0);
    let goal = machine.goal_position;
    assert_ne!(goal, list.objects[victim].position);
    assert!((goal[0] - 185.0).abs() <= 75.0 && (goal[1] - 205.0).abs() <= 75.0);
    assert_eq!(goal[0].fract(), 0.0);
    assert_eq!(goal[1].fract(), 0.0);
}

#[test]
fn enough_blows_close_together_set_off_a_historic_bonus_weapon() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::body::health;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.global_data.historic_damage_limit = 60;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let tank = data.things.find_index(b"PounderTank").unwrap();
    let target = data.things.find_index(b"ShellTarget").unwrap();
    let shooter = new_object(&mut list, &mut ctx, tank, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, target, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [105.0, 205.0, 0.0]).unwrap();
    // Straight ahead, as it cannot turn.
    set_position(&mut list, &ctx, victim, [145.0, 205.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    // Before the limit's frames have passed, the unsigned expiry would
    // forget every blow at once.
    for _ in 0..100 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let mut seen = Vec::new();
    for shots in [2, 1] {
        ai_attack_object_with_max_shots(
            &mut list,
            &mut ctx,
            shooter,
            module,
            victim,
            shots,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..20 {
            partition::update(&mut list, &mut ctx).unwrap();
            update_objects(&mut list, &mut ctx).unwrap();
        }
        seen.push(health(&list.objects[victim]));
    }
    // Two blows, then the third within the bonus time and radius sets off
    // the firestorm.
    assert_eq!(seen, [98.0, 47.0]);
}
