//! AI states driven by orders and scripts: attack moves, guarding, hunting,
//! team attacks and victim choice, repulsors and wandering, waypoint paths,
//! facing, deploy-style packing, cleaning areas and group attacks.

use super::*;

#[test]
fn a_computer_players_alert_move_turns_into_an_attack_move() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::player::PlayerType;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1].player_type = PlayerType::Computer;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    let walker = data.things.find_index(b"Walker").unwrap();
    let made = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[made].position = [101.3, 57.8, 0.0];
    let module = pathfind::ai_module(&list, made).unwrap();
    let ai = |list: &ObjectList| match &list.objects[made].modules[module].state {
        ModuleState::Ai(ai) => ai.as_ref().clone(),
        _ => unreachable!(),
    };
    let ModuleState::Ai(state) = &mut list.objects[made].modules[module].state else {
        unreachable!();
    };
    state.attitude = 1;

    ai_move_to_position(
        &mut list,
        &mut ctx,
        made,
        module,
        [73.0, 42.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    let state = ai(&list).machine.unwrap();
    assert!(matches!(state.state, AiStateId::MoveTo(_)));

    // Its first update, on frame 1, enters the attack move, heading for
    // the goal the move had, with its retries, from the AI; the old
    // state's update goes on, and the path asked for again is found on
    // that frame, after the updates.
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list);
    let machine = state.machine.clone().unwrap();
    let AiStateId::AttackMoveTo(attack) = machine.state else {
        panic!("not attack moving: {:?}", machine.state);
    };
    assert_eq!(machine.goal_position, attack.move_to.goal_position);
    assert_eq!(attack.retry_count, 5);
    assert_eq!(attack.frame_to_sleep_until, 0);
    assert_eq!(attack.command_source, CommandSource::Ai);
    assert_eq!(state.last_command_source, CommandSource::Ai);
    assert!(state.is_moving());
    assert!(list.pathfinder.queue.is_empty());
    assert!(!state.waiting_for_path);
    assert_eq!(state.path_timestamp, 1);

    // Its next update looks for a mood target every frame and finds no
    // one to attack.
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");
}

#[test]
fn an_attack_move_stops_to_attack_what_it_finds() {
    use iron_dunes_logic::ai::moving::ai_attack_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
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
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let goal = [300.0, 100.0, 0.0];
    ai_attack_move_to_position(
        &mut list,
        &mut ctx,
        shooter,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    let mut attacked = false;
    for _ in 0..200 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[shooter]);
        let AiStateId::AttackMoveTo(attack_move) = &state.machine.as_ref().unwrap().state else {
            panic!("no longer attack moving");
        };
        if let Some(attack) = &attack_move.attack {
            assert_eq!(attack.goal, list.objects[enemy].id);
            attacked = true;
        }
    }
    assert!(attacked);
}

#[test]
fn a_guard_follows_the_aggressor_it_answers_instead_of_stopping_in_range() {
    use iron_dunes_logic::ai::guard::ai_guard;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::module::{GuardMode, GuardStage, GuardTarget};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_inner_modifier_ai = 1.0;
    data.ai_data.guard_inner_modifier_human = 1.0;
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    data.ai_data.guard_enemy_scan_rate = 5;
    data.ai_data.guard_enemy_return_scan_rate = 5;
    data.ai_data.guard_chase_unit_frames = 1000;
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
    let spotter = data.things.find_index(b"Chaser").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let guard_of = |list: &ObjectList| {
        let state = last_ai(&list.objects[shooter]);
        match &state.machine.as_ref().unwrap().state {
            AiStateId::Guard(guard) => guard.clone(),
            _ => panic!("no longer guarding"),
        }
    };
    let run = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames| {
        for _ in 0..frames {
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
        }
    };

    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let spot = GuardTarget::Position([100.0, 100.0, 0.0]);
    let source = CommandSource::Script;
    ai_guard(
        &mut list,
        &mut ctx,
        shooter,
        module,
        spot,
        GuardMode::Normal,
        source,
    )
    .unwrap();
    run(&mut list, &mut ctx, 60);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1.0,
        kill: false,
        status_type: 0,
    };

    // An aggressor out of range is followed: `AIGuardAttackAggressorState`
    // builds its attack with `m_follow` (`AIGuard.cpp:840`), so the
    // approach goes on while the victim lives and can move, even in range
    // (`ea-AIStates.cpp:2759-2774`), and never drops into the aim state.
    let far = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, far, [220.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let info = DamageInfo {
        source: Some(far),
        ..info
    };
    attempt_damage(&mut list, &mut ctx, shooter, &info).unwrap();
    let far_id = list.objects[far].id;
    let (mut approached_in_range, mut aimed) = (false, false);
    for _ in 0..400 {
        run(&mut list, &mut ctx, 1);
        let guard = guard_of(&list);
        let Some(attack) = guard.attack.as_ref() else {
            continue;
        };
        if guard.stage != GuardStage::AttackAggressor || attack.goal != far_id {
            continue;
        }
        assert!(attack.follow, "the aggressor's attack follows");
        let [dx, dy, _] =
            [0, 1, 2].map(|i| list.objects[far].position[i] - list.objects[shooter].position[i]);
        let in_range = (dx * dx + dy * dy).sqrt() < 100.0;
        approached_in_range |=
            in_range && attack.stage == iron_dunes_logic::module::AttackStage::Approach;
        // The machine's default aim state runs once before the chase starts
        // from the guard spot; past that, only an ending approach could aim.
        aimed |= matches!(
            attack.stage,
            iron_dunes_logic::module::AttackStage::Aim
                | iron_dunes_logic::module::AttackStage::Fire
        ) && list.objects[shooter].position[0] > 110.0;
    }
    assert!(approached_in_range, "it went on approaching in range");
    assert!(
        !aimed,
        "a followed victim is never aimed at from the approach"
    );
}

#[test]
fn a_guard_returns_waits_attacks_what_comes_near_or_hits_it_and_comes_back() {
    use iron_dunes_logic::ai::guard::ai_guard;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::module::{GuardMode, GuardStage, GuardTarget};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_inner_modifier_ai = 1.0;
    data.ai_data.guard_inner_modifier_human = 1.0;
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    data.ai_data.guard_enemy_scan_rate = 5;
    data.ai_data.guard_enemy_return_scan_rate = 5;
    data.ai_data.guard_chase_unit_frames = 30;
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
    let spotter = data.things.find_index(b"Chaser").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let guard_of = |list: &ObjectList| {
        let state = last_ai(&list.objects[shooter]);
        match &state.machine.as_ref().unwrap().state {
            AiStateId::Guard(guard) => guard.clone(),
            _ => panic!("no longer guarding"),
        }
    };
    let run = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames| {
        for _ in 0..frames {
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
        }
    };

    // With the enemy out of range, it comes back and waits.
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let spot = GuardTarget::Position([100.0, 100.0, 0.0]);
    let source = CommandSource::Script;
    let normal = GuardMode::Normal;
    ai_guard(&mut list, &mut ctx, shooter, module, spot, normal, source).unwrap();
    assert_eq!(guard_of(&list).stage, GuardStage::Return);
    run(&mut list, &mut ctx, 60);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);

    // Something coming near is attacked; once gone, it goes back to waiting.
    set_position(&mut list, &ctx, enemy, [120.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    run(&mut list, &mut ctx, 10);
    let guard = guard_of(&list);
    assert_eq!(guard.stage, GuardStage::Inner);
    assert_eq!(guard.attack.as_ref().unwrap().goal, list.objects[enemy].id);
    assert!(!list.objects[enemy].effectively_dead);
    // Beyond the guard's range the attack gives up and it returns.
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    run(&mut list, &mut ctx, 300);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);
    assert!(guard_of(&list).attack.is_none());

    // Looking only for flyers it finds no one near, but answers being hit.
    let flying = GuardMode::FlyingUnitsOnly;
    ai_guard(&mut list, &mut ctx, shooter, module, spot, flying, source).unwrap();
    run(&mut list, &mut ctx, 40);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, enemy, [120.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: Some(enemy),
        amount: 1.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, shooter, &info).unwrap();
    let id = list.objects[enemy].id;
    let mut answered = false;
    for _ in 0..10 {
        run(&mut list, &mut ctx, 1);
        let guard = guard_of(&list);
        answered |= guard.stage == GuardStage::AttackAggressor && guard.nemesis == id;
    }
    assert!(answered);

    // A new order ends the guard.
    iron_dunes_logic::ai::hunt::ai_hunt(&mut list, &mut ctx, shooter, module, source).unwrap();
    assert!(matches!(
        last_ai(&list.objects[shooter])
            .machine
            .as_ref()
            .unwrap()
            .state,
        AiStateId::Hunt(_)
    ));
}

#[test]
fn a_team_hunts_with_a_weapon_button_until_someone_else_gives_an_order() {
    use iron_dunes_logic::ai::hunt::ai_hunt;
    use iron_dunes_logic::command_button::team_hunt_with_command_button;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::weapon::WeaponLock;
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
    let team = players.players[1].default_team;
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
    let hunter = data.things.find_index(b"Hunter").unwrap();
    let unit = new_object(&mut list, &mut ctx, hunter, team, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, unit, [100.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let hunt_module = list.objects[unit]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::CommandButtonHunt { .. }))
        .unwrap();
    let ai_module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let button_of = |list: &ObjectList| match list.objects[unit].modules[hunt_module].state {
        ModuleState::CommandButtonHunt { button } => button,
        _ => unreachable!("a command button hunt"),
    };
    let rifle = data.commands.find_button(b"Command_HuntRifle").unwrap();
    let stop = data.commands.find_button(b"Command_HuntStop").unwrap();
    let team = team.unwrap();

    // A button that does not hunt changes nothing.
    team_hunt_with_command_button(&mut list, &mut ctx, team, stop).unwrap();
    assert_eq!(button_of(&list), None);

    // The weapon button sets it hunting with that weapon, locked.
    team_hunt_with_command_button(&mut list, &mut ctx, team, rifle).unwrap();
    assert_eq!(button_of(&list), Some(rifle));
    assert_eq!(
        last_ai(&list.objects[unit]).last_command_source,
        CommandSource::Ai
    );
    assert!(matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Hunt(_)
    ));
    let lock = |list: &ObjectList| {
        let set = &list.objects[unit].weapon_set;
        (set.current, set.lock)
    };
    assert_eq!(lock(&list), (1, WeaponLock::Temporarily));
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(button_of(&list), Some(rifle));

    // An order from a script ends the hunt at its next update.
    ai_hunt(&mut list, &mut ctx, unit, ai_module, CommandSource::Script).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(button_of(&list), None);
}

#[test]
fn a_unit_that_can_be_repulsed_flees_a_threat_then_wanders_until_the_next() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::AiStateId;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.repulsed_distance = 40.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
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
        enable_repulsors: true,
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
    let bystander = data.things.find_index(b"Bystander").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let unit = new_object(&mut list, &mut ctx, bystander, mine, 0).unwrap();
    let threat = new_object(&mut list, &mut ctx, spotter, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [400.0, 400.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, threat, [440.0, 400.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let run = |list: &mut ObjectList,
               ctx: &mut NewObjectContext<'_>,
               done: &dyn Fn(&ObjectList) -> bool| {
        for _ in 0..600 {
            let frame = ctx.frame;
            pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
            partition::update(list, ctx).unwrap();
            update_objects(list, ctx).unwrap();
            if done(list) {
                return true;
            }
        }
        false
    };
    let state_is = |list: &ObjectList, f: fn(&AiStateId) -> bool| {
        f(&last_ai(&list.objects[unit]).machine.as_ref().unwrap().state)
    };
    let fleeing = |s: &AiStateId| matches!(s, AiStateId::MoveAwayFromRepulsors(_));
    let wandering = |s: &AiStateId| matches!(s, AiStateId::WanderInPlace(_));

    // It sees the threat while idle and runs, away from it, past what it can
    // see and the repulsed distance as near as the path's last cell allows.
    assert!(run(&mut list, &mut ctx, &|l| state_is(l, fleeing)));
    assert_eq!(
        last_ai(&list.objects[unit]).repulsors[0],
        list.objects[threat].id
    );
    assert!(last_ai(&list.objects[unit]).is_safe_path);
    assert!(run(&mut list, &mut ctx, &|l| state_is(l, wandering)));
    let at = list.objects[unit].position;
    let (dx, dy) = (at[0] - 440.0, at[1] - 400.0);
    assert!((dx * dx + dy * dy).sqrt() > 90.0, "still near, at {at:?}");

    // Out of its sight it stays; brought near, it runs again.
    let there = [at[0] + 30.0, at[1], 0.0];
    set_position(&mut list, &ctx, threat, there).unwrap();
    assert!(run(&mut list, &mut ctx, &|l| state_is(l, fleeing)));
}

#[test]
fn a_team_attack_takes_the_closest_member_of_the_victim_team_in_turn() {
    use iron_dunes_logic::ai::hunt::ai_attack_team;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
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
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let other = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, other, [90.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let victims = theirs.unwrap();
    let source = CommandSource::Script;
    ai_attack_team(&mut list, &mut ctx, shooter, module, victims, 1000, source).unwrap();
    let goal = |list: &ObjectList| {
        let state = last_ai(&list.objects[shooter]);
        match &state.machine.as_ref().unwrap().state {
            AiStateId::Hunt(hunt) => hunt.attack.as_ref().map(|a| a.goal),
            _ => None,
        }
    };
    // The closest first, then the other once that is gone, then idle.
    assert_eq!(goal(&list), Some(list.objects[other].id));
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, other).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(goal(&list), Some(list.objects[enemy].id));
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, enemy).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert!(matches!(
        last_ai(&list.objects[shooter])
            .machine
            .as_ref()
            .unwrap()
            .state,
        AiStateId::Idle
    ));
}

/// `AIAttackSquadState::chooseVictim` by difficulty
/// (`reference/ea-AIStates.cpp:5964-6018`): the controlling player's
/// difficulty picks the victim, a player's order is hard and
/// `ChooseVictimAlwaysUsesNormal` normal. Easy draws a random selectable
/// member, normal takes the closest and hard the squad's first.
#[test]
fn a_team_attacks_victim_follows_the_difficulty() {
    use iron_dunes_logic::ai::hunt::ai_attack_team;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::{
        PlayerType, Relationship, DIFFICULTY_EASY, DIFFICULTY_HARD, DIFFICULTY_NORMAL,
    };
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    // (difficulty, source) -> (victim, the far first member, the near second
    // member, the draw a random pick would make).
    let run = |difficulty: i32, source: CommandSource| {
        let Game {
            mut data,
            mut players,
            mut teams,
        } = new_game(false);
        players.players[1]
            .relations
            .insert(0, Relationship::Enemies);
        // The sides' only player is made human; this one is a computer.
        players.players[1].set_player_type(PlayerType::Computer, false, false);
        players.players[1].ai.as_mut().unwrap().difficulty = difficulty;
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
        let spotter = data.things.find_index(b"Spotter").unwrap();
        let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
        let near = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
        let set_position = iron_dunes_logic::object::set_position;
        set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
        set_position(&mut list, &ctx, near, [90.0, 100.0, 0.0]).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        let module = list.objects[shooter]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        // The team lists its newest member first, as the squad does.
        let far = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
        set_position(&mut list, &ctx, far, [140.0, 100.0, 0.0]).unwrap();
        // getLiveObjects keeps only what can be selected.
        for victim in [near, far] {
            list.objects[victim].is_selectable = true;
        }
        partition::update(&mut list, &mut ctx).unwrap();
        let mut draw = ctx.random.clone();
        let draw = draw.inclusive_i32(0, 1);
        let victims = theirs.unwrap();
        ai_attack_team(&mut list, &mut ctx, shooter, module, victims, 1000, source).unwrap();
        let state = last_ai(&list.objects[shooter]);
        let goal = match &state.machine.as_ref().unwrap().state {
            AiStateId::Hunt(hunt) => hunt.attack.as_ref().map(|a| a.goal),
            _ => None,
        };
        let id = |o: usize| list.objects[o].id;
        (goal, id(far), id(near), draw)
    };
    let (goal, _, near, _) = run(DIFFICULTY_NORMAL, CommandSource::Script);
    assert_eq!(goal, Some(near));
    // Hard, or a player's order at any difficulty: the squad's first member.
    let (goal, far, _, _) = run(DIFFICULTY_HARD, CommandSource::Script);
    assert_eq!(goal, Some(far));
    let (goal, far, _, _) = run(DIFFICULTY_NORMAL, CommandSource::Player);
    assert_eq!(goal, Some(far));
    // Easy: GameLogicRandomValue(0, 1) over the squad's live members.
    let (goal, far, near, draw) = run(DIFFICULTY_EASY, CommandSource::Script);
    assert_eq!(goal, Some(if draw == 0 { far } else { near }));
}

/// `AIAttackSquadState::chooseVictim` at the normal difficulty filters with
/// `PartitionFilterAcceptOnSquad`, which refuses what is effectively dead
/// (`ea-PartitionManager.cpp:5265-5268`). MD_CHI02 at 485: terrorists whose
/// attack ended picked a dying squad member, failed at once and drew a second
/// idle offset; retail's took the next living one.
#[test]
fn a_team_attack_passes_over_a_closer_member_that_is_effectively_dead() {
    use iron_dunes_logic::ai::hunt::ai_attack_team;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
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
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let other = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, other, [90.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    // The closer member is dying: killed, not yet destroyed.
    list.objects[other].effectively_dead = true;
    let victims = theirs.unwrap();
    let source = CommandSource::Script;
    ai_attack_team(&mut list, &mut ctx, shooter, module, victims, 1000, source).unwrap();
    let state = last_ai(&list.objects[shooter]);
    let goal = match &state.machine.as_ref().unwrap().state {
        AiStateId::Hunt(hunt) => hunt.attack.as_ref().map(|a| a.goal),
        _ => None,
    };
    assert_eq!(goal, Some(list.objects[enemy].id));
}

#[test]
fn a_hunting_unit_attacks_the_closest_enemy_anywhere_then_goes_idle() {
    use iron_dunes_logic::ai::hunt::ai_hunt;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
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
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    // The hunt finds its victim far beyond sight, and attacks it within a
    // second.
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    ai_hunt(&mut list, &mut ctx, shooter, module, CommandSource::Script).unwrap();
    let mut attacked = false;
    for _ in 0..40 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[shooter]);
        let AiStateId::Hunt(hunt) = &state.machine.as_ref().unwrap().state else {
            panic!("no longer hunting");
        };
        if let Some(attack) = &hunt.attack {
            assert_eq!(attack.goal, list.objects[enemy].id);
            attacked = true;
        }
    }
    assert!(attacked);
    // With the victim gone, it finds nothing at its next scan and goes idle.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, enemy).unwrap();
    for _ in 0..60 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let state = last_ai(&list.objects[shooter]);
    assert!(matches!(
        state.machine.as_ref().unwrap().state,
        AiStateId::Idle
    ));
}

#[test]
fn a_hunt_scan_that_finds_no_one_ends_the_attack_of_a_dying_hunter() {
    // `AIHuntState::update` hands its sub-machine the scan's victim, null
    // when it finds no one (`ea-AIStates.cpp:7219`), and the object attack's
    // update then finds no victim and succeeds, into the sub-machine's idle
    // state and its `AIIdleState::onEnter` draw (`ea-AIStates.cpp:5596-5602`).
    // In 15-07-24 frame 10365 a dying Tank Hunter's scan found no one, since
    // a dead unit cannot attack, and retail drew that idle offset before the
    // AI's death check. The port took the cleared goal for a position attack
    // and kept attacking without the draw.
    use iron_dunes_logic::ai::hunt::ai_hunt;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Sink(Rc<RefCell<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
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
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let hunter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, hunter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[hunter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_hunt(&mut list, &mut ctx, hunter, module, CommandSource::Script).unwrap();
    let hunt_of = |list: &ObjectList| match &last_ai(&list.objects[hunter])
        .machine
        .as_ref()
        .unwrap()
        .state
    {
        AiStateId::Hunt(hunt) => Some((hunt.next_enemy_scan_time, hunt.attack.is_some())),
        _ => None,
    };
    // Hunt until a scan has found the enemy, then on to the next scan.
    while !hunt_of(&list).expect("hunting").1 {
        update_objects(&mut list, &mut ctx).unwrap();
        assert!(ctx.frame < 100, "no attack");
    }
    while ctx.frame < hunt_of(&list).expect("hunting").0 {
        update_objects(&mut list, &mut ctx).unwrap();
        assert!(hunt_of(&list).expect("hunting").1, "the attack ended early");
    }
    // The hunter dies just before that scan.
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: Some(enemy),
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, hunter, &info).unwrap();
    assert!(list.objects[hunter].effectively_dead);
    let log = Rc::new(RefCell::new(Vec::new()));
    iron_dunes_core::random::install_logic_rng_log(Sink(log.clone()));
    update_objects(&mut list, &mut ctx).unwrap();
    iron_dunes_core::random::take_logic_rng_log();
    let log = String::from_utf8(log.borrow().clone()).unwrap();
    let idle_draws = log
        .lines()
        .filter(|line| line.contains("(0 - 60)") && line.contains("hunt.rs"))
        .count();
    assert_eq!(idle_draws, 1, "{log}");
}

#[test]
fn a_cleaner_told_to_an_area_goes_cleans_it_and_gives_up_for_other_orders() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::special_power::do_special_power_at_location;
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
    let cleaner = data.things.find_index(b"Cleaner").unwrap();
    let spill = data.things.find_index(b"Spill").unwrap();
    let unit = new_object(&mut list, &mut ctx, cleaner, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let spill = new_object(&mut list, &mut ctx, spill, neutral, 0).unwrap();
    set_position(&mut list, &ctx, unit, [50.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, spill, [300.0, 200.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let ai_at = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let range = |list: &ObjectList| {
        list.objects[unit]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::CleanupHazard { move_range, .. } => Some(move_range),
                _ => None,
            })
            .unwrap()
    };
    step(&mut list, &mut ctx);
    // Too far for its own scan, it ignores the spill until told.
    assert_eq!(iron_dunes_logic::body::health(&list.objects[spill]), 10.0);
    do_special_power_at_location(
        &mut list,
        &mut ctx,
        unit,
        b"CleanupSpot",
        [300.0, 200.0, 0.0],
    )
    .unwrap();
    assert_eq!(range(&list), 300.0);
    for _ in 0..1500 {
        step(&mut list, &mut ctx);
        if range(&list) == 0.0 {
            break;
        }
    }
    assert!(list.objects[spill].effectively_dead, "the spill is cleaned");
    assert_eq!(range(&list), 0.0, "the area is done");
    let [x, _, _] = list.objects[unit].position;
    assert!((x - 300.0).abs() < 25.0, "back at the area, at {x}");

    // Told again, a script's order calls it off.
    do_special_power_at_location(
        &mut list,
        &mut ctx,
        unit,
        b"CleanupSpot",
        [300.0, 200.0, 0.0],
    )
    .unwrap();
    ai_move_to_position(
        &mut list,
        &mut ctx,
        unit,
        ai_at,
        [100.0, 100.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    step(&mut list, &mut ctx);
    assert_eq!(range(&list), 0.0);
}

#[test]
fn a_deploy_style_unit_unpacks_to_attack_and_packs_to_move() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, DeployStage, ModuleState};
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
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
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
    let set_position = iron_dunes_logic::object::set_position;
    let rocketeer = data.things.find_index(b"Rocketeer").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let unit = new_object(&mut list, &mut ctx, rocketeer, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, victim, [260.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let stage = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => ai.deploy_stage,
        _ => unreachable!(),
    };
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let health = |list: &ObjectList| iron_dunes_logic::body::health(&list.objects[victim]);
    let full = health(&list);
    // In range, it unpacks for a second before it can fire.
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        unit,
        module,
        victim,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
    step(&mut list, &mut ctx);
    step(&mut list, &mut ctx);
    assert_eq!(stage(&list), DeployStage::Deploy);
    for _ in 0..20 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::Deploy);
    assert_eq!(health(&list), full);
    for _ in 0..12 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::ReadyToAttack);
    for _ in 0..30 {
        step(&mut list, &mut ctx);
        if health(&list) < full {
            break;
        }
    }
    assert!(health(&list) < full);
    // Told to move, it packs up, and only then goes.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        unit,
        module,
        [400.0, 200.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
    step(&mut list, &mut ctx);
    pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
    step(&mut list, &mut ctx);
    assert_eq!(stage(&list), DeployStage::Undeploy);
    let x = list.objects[unit].position[0];
    for _ in 0..20 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::Undeploy);
    assert_eq!(list.objects[unit].position[0], x);
    for _ in 0..80 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::ReadyToMove);
    assert!(list.objects[unit].position[0] > x + 10.0);
}

#[test]
fn units_wander_panic_and_follow_exact_paths_and_teams_keep_together() {
    use iron_dunes_logic::ai::moving::ai_follow_waypoint_path_as_team;
    use iron_dunes_logic::ai::wander::{
        ai_follow_waypoint_path_exact, ai_wander, ai_wander_in_place,
    };
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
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
    let thing = data.things.find_index(b"Hauler").unwrap();
    let group = ctx.players.players[0].default_team;
    let new_unit =
        |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: Option<usize>, y: f32| {
            let unit = new_object(list, ctx, thing, team, 0).unwrap();
            set_position(list, ctx, unit, [100.0, y, 0.0]).unwrap();
            unit
        };
    let (roamer, panicker, exact, near, far) = (
        new_unit(&mut list, &mut ctx, team, 200.0),
        new_unit(&mut list, &mut ctx, team, 150.0),
        new_unit(&mut list, &mut ctx, team, 250.0),
        new_unit(&mut list, &mut ctx, group, 180.0),
        new_unit(&mut list, &mut ctx, group, 220.0),
    );
    let settled = new_unit(&mut list, &mut ctx, team, 120.0);
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, unit| pathfind::ai_module(list, unit).unwrap();
    let m = ai_of(&list, roamer);
    ai_wander_in_place(&mut list, &mut ctx, roamer, m, CommandSource::Ai).unwrap();
    let m = ai_of(&list, panicker);
    ai_wander(&mut list, &mut ctx, panicker, m, 0, true, CommandSource::Ai).unwrap();
    let m = ai_of(&list, exact);
    ai_follow_waypoint_path_exact(&mut list, &mut ctx, exact, m, 0, false, CommandSource::Ai)
        .unwrap();
    let m = ai_of(&list, settled);
    ai_wander(&mut list, &mut ctx, settled, m, 1, false, CommandSource::Ai).unwrap();
    let origin = list.objects[roamer].position;
    let mut roamed: f32 = 0.0;
    let state_of =
        |list: &ObjectList, unit| last_ai(&list.objects[unit]).machine.clone().unwrap().state;
    assert!(matches!(state_of(&list, panicker), AiStateId::Wander(w) if w.panic));
    for _ in 0..1500 {
        update_objects(&mut list, &mut ctx).unwrap();
        let at = list.objects[roamer].position;
        roamed = roamed.max((at[0] - origin[0]).hypot(at[1] - origin[1]));
    }
    // Wandering in place never ends and goes somewhere near where it began.
    assert!(matches!(
        state_of(&list, roamer),
        AiStateId::WanderInPlace(_)
    ));
    assert!(roamed > 1.0, "{roamed}");
    assert!(roamed < 100.0, "{roamed}");
    // The others went along their paths, and ended idle at the last waypoint.
    for unit in [panicker, exact, settled] {
        let state = last_ai(&list.objects[unit]);
        assert!(state.is_idle(), "{:?}", state_of(&list, unit));
        assert!(list.objects[unit].position[0] > 250.0);
    }
    assert_eq!(last_ai(&list.objects[exact]).completed_waypoint, Some(0));
    assert_eq!(last_ai(&list.objects[panicker]).completed_waypoint, Some(1));
    // A team keeps its members' offsets from its center and goes on together.
    for unit in [near, far] {
        let m = ai_of(&list, unit);
        ai_follow_waypoint_path_as_team(&mut list, &mut ctx, unit, m, 0, CommandSource::Ai)
            .unwrap();
    }
    assert_eq!(ctx.teams.teams[group.unwrap()].current_waypoint, Some(0));
    for _ in 0..1500 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(last_ai(&list.objects[near]).is_idle());
    assert!(last_ai(&list.objects[far]).is_idle());
    let (a, b) = (list.objects[near].position, list.objects[far].position);
    assert!(a[0] > 250.0 && b[0] > 250.0, "{a:?} {b:?}");
    assert!(b[1] - a[1] > 20.0, "{a:?} {b:?}");
}

/// `StateMachine::clear` of a wander-in-place or an exact waypoint path runs
/// only the state's `onExit` and never enters AI_IDLE, so a new command draws
/// no idle sleep offset (`reference/ea-StateMachine.cpp:351-370`,
/// `ea-AIStates.cpp:2336-2344, 4738-4741`). And a new locomotor set has the
/// object's group recompute its speed (`ea-AIUpdate.cpp:857-891`).
#[test]
fn clearing_a_wander_draws_no_idle_offset_and_a_new_locomotor_set_dirties_the_group() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::ai::wander::{ai_follow_waypoint_path_exact, ai_wander_in_place};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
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
    let thing = data.things.find_index(b"Bystander").unwrap();
    let unit = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, y: f32| {
        let unit = new_object(list, ctx, thing, team, 0).unwrap();
        set_position(list, ctx, unit, [100.0, y, 0.0]).unwrap();
        unit
    };
    let (idler, roamer, exact) = (
        unit(&mut list, &mut ctx, 150.0),
        unit(&mut list, &mut ctx, 200.0),
        unit(&mut list, &mut ctx, 250.0),
    );
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, unit| pathfind::ai_module(list, unit).unwrap();

    // The roamer's group is clean before it changes locomotor sets.
    let group = list.ai_groups.create_group();
    assert!(list.ai_groups.add_member(group, list.objects[roamer].id));
    let mut groups = std::mem::take(&mut list.ai_groups);
    groups.get_speed(&list, &ctx, group).unwrap();
    list.ai_groups = groups;
    assert!(!list.ai_groups.group(group).unwrap().dirty());
    let m = ai_of(&list, roamer);
    ai_wander_in_place(&mut list, &mut ctx, roamer, m, CommandSource::Ai).unwrap();
    assert!(list.ai_groups.group(group).unwrap().dirty());

    let m = ai_of(&list, exact);
    ai_follow_waypoint_path_exact(&mut list, &mut ctx, exact, m, 0, false, CommandSource::Ai)
        .unwrap();
    for _ in 0..5 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // A player's move draws the same from a wander or an exact path as
    // from idle: no idle sleep offset.
    let draws = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, unit| {
        let before = ctx.random.state();
        let m = pathfind::ai_module(list, unit).unwrap();
        ai_move_to_position(
            list,
            ctx,
            unit,
            m,
            [300.0, 300.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        let after = ctx.random.state();
        let mut probe = Random::from_state(before);
        let mut n = 0;
        while probe.state() != after {
            probe.next_u32();
            n += 1;
            assert!(n < 1000);
        }
        n
    };
    let from_idle = draws(&mut list, &mut ctx, idler);
    assert_eq!(draws(&mut list, &mut ctx, roamer), from_idle);
    assert_eq!(draws(&mut list, &mut ctx, exact), from_idle);
}

/// `AIFollowWaypointPathExactState::onEnter` gives the waypoint to the
/// machine's goal, never to its own `AIInternalMoveToState::m_goalPosition`,
/// which keeps the constructor's zero (`ea-AIStateMachine.h:253`,
/// `ea-AIStates.cpp:4287-4330`). A follower whose path `destroyObject` took
/// away repaths to that zero (`ea-AIStates.cpp:1607`), not to the waypoint
/// (MD_CHI05's deleted CINE_Invaders01 at 1234).
#[test]
fn an_exact_path_follower_repaths_to_its_states_zero_goal() {
    use iron_dunes_logic::ai::wander::ai_follow_waypoint_path_exact;
    use iron_dunes_logic::destroy::destroy_object;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 300.0, vec![1]), waypoint(2, 400.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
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
    let thing = data.things.find_index(b"Bystander").unwrap();
    let exact = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    set_position(&mut list, &ctx, exact, [100.0, 200.0, 0.0]).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let m = pathfind::ai_module(&list, exact).unwrap();
    ai_follow_waypoint_path_exact(&mut list, &mut ctx, exact, m, 0, false, CommandSource::Ai)
        .unwrap();
    let machine = last_ai(&list.objects[exact]).machine.clone().unwrap();
    assert_eq!(machine.goal_position, [300.0, 200.0, 0.0]);
    let AiStateId::FollowWaypointExact(state) = machine.state else {
        panic!("not following the exact path: {:?}", machine.state);
    };
    assert_eq!(state.move_to.goal_position, [0.0; 3]);
    for _ in 0..3 {
        ctx.frame += 1;
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // Deleted at the start of a frame, it still updates before the frame's
    // end takes it out of the world.
    ctx.frame += 1;
    destroy_object(&mut list, &mut ctx, exact).unwrap();
    iron_dunes_logic::frame::update_sleepy_modules(&mut list, &mut ctx).unwrap();
    let ai = last_ai(&list.objects[exact]);
    assert!(ai.waiting_for_path);
    assert_eq!(ai.requested_destination, [0.0; 3]);
    assert!(!ai.is_final_goal);
}

#[test]
fn a_computer_players_alert_unit_attacks_along_its_waypoint_path() {
    use iron_dunes_logic::ai::moving::ai_follow_waypoint_path;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1].player_type = iron_dunes_logic::player::PlayerType::Computer;
    players.players[1]
        .relations
        .insert(0, iron_dunes_logic::player::Relationship::Enemies);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.alert_range_modifier = 1.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (team, theirs) = (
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
    let thing = data.things.find_index(b"Chaser").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let unit = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [150.0, 180.0, 0.0]).unwrap();
    iron_dunes_logic::partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, unit).unwrap();
    let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
        unreachable!();
    };
    state.attitude = 1;
    ai_follow_waypoint_path(&mut list, &mut ctx, unit, module, 0, CommandSource::Ai).unwrap();
    let follow_of =
        |list: &ObjectList| match last_ai(&list.objects[unit]).machine.clone().unwrap().state {
            AiStateId::FollowWaypointPath(follow) => Some(follow),
            _ => None,
        };
    assert!(!follow_of(&list).unwrap().attack_follow);
    // Its first update turns it to attacking along the path, and it attacks.
    let mut attacked = false;
    for _ in 0..200 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if let Some(follow) = follow_of(&list) {
            assert!(follow.attack_follow);
            attacked |= follow.attack.is_some();
        }
        if attacked {
            break;
        }
    }
    assert!(attacked);
    // With the enemy gone it goes on to the end of its path, then idles.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, enemy).unwrap();
    for _ in 0..3000 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if follow_of(&list).is_none() {
            break;
        }
    }
    assert!(follow_of(&list).is_none());
    let at = list.objects[unit].position;
    assert!((at[0] - 300.0).hypot(at[1] - 200.0) < 40.0, "{at:?}");
}

#[test]
fn a_unit_walks_its_waypoint_path_to_the_end_and_goes_idle() {
    use iron_dunes_logic::ai::moving::ai_follow_waypoint_path;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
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
    let thing = data.things.find_index(b"Hauler").unwrap();
    let unit = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, unit).unwrap();
    ai_follow_waypoint_path(&mut list, &mut ctx, unit, module, 0, CommandSource::Ai).unwrap();
    let mut furthest: f32 = 0.0;
    for _ in 0..3000 {
        update_objects(&mut list, &mut ctx).unwrap();
        furthest = furthest.max(list.objects[unit].position[0]);
        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!();
        };
        if state.is_idle() {
            break;
        }
    }
    let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
        unreachable!();
    };
    assert!(state.is_idle());
    // It went through the first waypoint to the last.
    assert!(furthest > 250.0, "{furthest}");
    assert!((list.objects[unit].position[0] - 300.0).abs() < 20.0);
}

#[test]
fn an_idle_unit_finds_a_repulsor_within_its_vision() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let run = |repulsor_at: [f32; 3]| {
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
            enable_repulsors: true,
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
        let scout = data.things.find_index(b"Scout").unwrap();
        let rock = data.things.find_index(b"Rock").unwrap();
        let made = new_object(&mut list, &mut ctx, scout, player, 0).unwrap();
        list.objects[made].position = [105.0, 105.0, 0.0];
        let repulsor = new_object(&mut list, &mut ctx, rock, player, 0).unwrap();
        list.objects[repulsor].position = repulsor_at;
        list.objects[repulsor].status |= 1 << 9;
        update_objects(&mut list, &mut ctx)?;
        update_objects(&mut list, &mut ctx)?;
        Ok::<bool, std::io::Error>(matches!(
            last_ai(&list.objects[made]).machine.as_ref().unwrap().state,
            iron_dunes_logic::module::AiStateId::MoveAwayFromRepulsors(_)
        ))
    };
    // Measured between the bounding circles (radii 5 and 1), but only in
    // the cells within the range's 101 (1 unit) cells: 104.5 between
    // centers is within 100 of the circles, yet its cells are too far.
    assert!(!run([211.0, 105.0, 0.0]).unwrap());
    assert!(!run([209.5, 105.0, 0.0]).unwrap());
    assert!(run([205.0, 105.0, 0.0]).unwrap());
}

#[test]
fn a_mob_member_too_far_from_its_nexus_runs_back() {
    run_frames(b"MobNexus", 40, |list, made, frame| {
        let id = list.objects[made].id;
        let Some(member) = list.objects.iter().position(|o| o.producer == id) else {
            assert!(frame < 5, "no member by frame {frame}");
            return;
        };
        if frame == 40 {
            // Its first task, within 21 frames, finds the nexus standing.
            let state = last_ai(&list.objects[member]);
            assert_eq!(state.current_locomotor_set, Some(4));
            assert!(state.is_moving);
        }
    })
    .unwrap();
}

#[test]
fn a_unit_told_to_face_a_place_turns_to_it_and_goes_idle() {
    use iron_dunes_logic::ai::face::ai_face_command;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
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
    let grenadier = data.things.find_index(b"Grenadier").unwrap();
    let unit = new_object(&mut list, &mut ctx, grenadier, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, unit, [100.0, 100.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    step(&mut list, &mut ctx);
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    assert_eq!(list.objects[unit].orientation, 0.0);
    ai_face_command(
        &mut list,
        &mut ctx,
        unit,
        module,
        None,
        [100.0, 200.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    let state = |list: &ObjectList| {
        last_ai(&list.objects[unit])
            .machine
            .as_ref()
            .unwrap()
            .state
            .clone()
    };
    assert!(matches!(state(&list), AiStateId::Face { .. }));
    for _ in 0..90 {
        step(&mut list, &mut ctx);
    }
    // Facing up the map, within about two degrees, and done.
    let angle = list.objects[unit].orientation;
    assert!(
        (angle - std::f32::consts::FRAC_PI_2).abs() < 0.035,
        "{angle}"
    );
    assert_eq!(list.objects[unit].position[0], 100.0);
    assert_eq!(state(&list), AiStateId::Idle);
}

#[test]
fn a_group_told_to_attack_a_unit_attacks_it_but_the_held_do_not() {
    use iron_dunes_logic::ai::group::group_attack_object;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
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
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let near = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let held = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, near, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, far, [60.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, held, [80.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    // DISABLED_HELD.
    list.objects[held].disabled_mask |= 1 << 3;
    group_attack_object(
        &mut list,
        &mut ctx,
        &[far, held, near],
        enemy,
        -1,
        CommandSource::Script,
    )
    .unwrap();
    let goal = |list: &ObjectList, at: usize| match &last_ai(&list.objects[at])
        .machine
        .as_ref()
        .unwrap()
        .state
    {
        AiStateId::Attack(attack) => Some(attack.goal),
        _ => None,
    };
    let id = list.objects[enemy].id;
    assert_eq!(goal(&list, near), Some(id));
    assert_eq!(goal(&list, far), Some(id));
    assert_eq!(goal(&list, held), None);
}

#[test]
fn a_wanderer_standing_still_sets_off_somewhere_near() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::AiStateId;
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
    let _ = theirs;
    let wanderer = data.things.find_index(b"Wanderer").unwrap();
    let made = new_object(&mut list, &mut ctx, wanderer, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, made, [105.0, 105.0, 0.0]).unwrap();
    let state = |list: &ObjectList| {
        last_ai(&list.objects[made])
            .machine
            .as_ref()
            .unwrap()
            .state
            .clone()
    };
    assert_eq!(state(&list), AiStateId::Idle);
    for _ in 0..2 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // On its first update, it heads 5 to 50 off on each axis (its goal
    // then adjusted to a cell).
    let AiStateId::MoveTo(move_to) = state(&list) else {
        panic!("not moving: {:?}", state(&list));
    };
    for axis in 0..2 {
        let off = move_to.goal_position[axis] - 105.0;
        assert!((0.0..=60.0).contains(&off), "{off}");
    }
}
