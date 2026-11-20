//! Containers: caves and tunnel networks, transports and their teams, Chinooks
//! and combat drops, garrisons and fire points, pilots, hijackers and
//! unmanned vehicles, reinforcements and heal pads.

use super::*;

#[test]
fn caves_of_one_index_are_joined_and_taken_by_whoever_is_inside() {
    use iron_dunes_logic::ai::deliver::ai_exit;
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::contain::try_to_set_cave_index;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::upgrade::on_build_complete;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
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
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let neutral = players.players[0].default_team;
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
    let (grotto, trooper) = (
        data.things.find_index(b"Grotto").unwrap(),
        data.things.find_index(b"Trooper").unwrap(),
    );
    let near = new_object(&mut list, &mut ctx, grotto, neutral, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, grotto, neutral, 0).unwrap();
    let apart = new_object(&mut list, &mut ctx, grotto, neutral, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    set_position(&mut list, &ctx, near, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, far, [400.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, apart, [400.0, 300.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    for cave in [near, far, apart] {
        on_build_complete(&mut list, cave, &mut ctx).unwrap();
    }
    assert_eq!(list.cave_trackers.len(), 3);
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().tunnel_ids.len(), 3);

    // Another index, while no one is inside: the cave leaves the others.
    try_to_set_cave_index(&mut list, &mut ctx, apart, 4).unwrap();
    let apart_id = list.objects[apart].id;
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().tunnel_ids.len(), 2);
    assert_eq!(
        list.cave_trackers[4].as_ref().unwrap().tunnel_ids,
        [apart_id]
    );

    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let run = |list: &mut ObjectList,
               ctx: &mut NewObjectContext<'_>,
               frames: u32,
               done: &dyn Fn(&ObjectList) -> bool| {
        for _ in 0..frames {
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
    run(&mut list, &mut ctx, 2, &|_| false);

    // The first one in takes all the joined caves for its player, not the one
    // of another index.
    let source = CommandSource::Script;
    ai_enter(&mut list, &mut ctx, unit, module, near, source).unwrap();
    assert!(run(&mut list, &mut ctx, 900, &|l| l.objects[unit]
        .contained_by
        .is_some()));
    let (neutral, mine) = (neutral.unwrap(), mine.unwrap());
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().contained, [unit]);
    assert_eq!(list.objects[near].team, mine);
    assert_eq!(list.objects[far].team, mine);
    assert_eq!(list.objects[apart].team, neutral);

    // No change of index with someone inside.
    try_to_set_cave_index(&mut list, &mut ctx, far, 4).unwrap();
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().tunnel_ids.len(), 2);

    // Out again, and they all go back.
    ai_exit(&mut list, &mut ctx, unit, module).unwrap();
    assert!(run(&mut list, &mut ctx, 30, &|l| l.objects[unit]
        .contained_by
        .is_none()));
    assert!(list.cave_trackers[2].as_ref().unwrap().contained.is_empty());
    assert_eq!(list.objects[near].team, neutral);
    assert_eq!(list.objects[far].team, neutral);
}

#[test]
fn a_tunnel_system_holds_and_heals_who_enters_until_the_last_tunnel_caves_in() {
    use iron_dunes_logic::ai::deliver::ai_exit;
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::body::{health, max_health};
    use iron_dunes_logic::destroy::destroy_object;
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
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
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
        max_tunnel_capacity: 0,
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
    let (warren, trooper) = (
        data.things.find_index(b"Warren").unwrap(),
        data.things.find_index(b"Trooper").unwrap(),
    );
    let first = new_object(&mut list, &mut ctx, warren, team, 0).unwrap();
    let second = new_object(&mut list, &mut ctx, warren, team, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, team, 0).unwrap();
    let unit_id = list.objects[unit].id;
    set_position(&mut list, &ctx, first, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, second, [400.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let run = |list: &mut ObjectList,
               ctx: &mut NewObjectContext<'_>,
               frames: u32,
               done: &dyn Fn(&ObjectList) -> bool| {
        for _ in 0..frames {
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
    run(&mut list, &mut ctx, 2, &|_| false);
    let source = CommandSource::Script;

    // No room at all: it stays where it was told nothing.
    ai_enter(&mut list, &mut ctx, unit, module, first, source).unwrap();
    assert!(!matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Enter(_)
    ));

    // With room, it walks in and is held, on the system's list.
    ctx.max_tunnel_capacity = 10;
    ai_enter(&mut list, &mut ctx, unit, module, first, source).unwrap();
    assert!(run(&mut list, &mut ctx, 900, &|l| l.objects[unit]
        .contained_by
        .is_some()));
    assert_eq!(list.objects[unit].contained_by, Some(first));
    let inside = |ctx: &NewObjectContext<'_>| {
        ctx.players.players[1]
            .tunnel_system
            .as_ref()
            .unwrap()
            .contained
            .clone()
    };
    assert_eq!(inside(&ctx), [unit]);
    assert_ne!(list.objects[unit].disabled_mask, 0);

    // Inside, it heals at a share of its health each frame.
    let hurt = max_health(&list.objects[unit]) / 2.0;
    let info = iron_dunes_logic::body::DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: hurt,
        kill: false,
        status_type: 0,
    };
    iron_dunes_logic::body::attempt_damage(&mut list, &mut ctx, unit, &info).unwrap();
    assert_eq!(health(&list.objects[unit]), hurt);
    run(&mut list, &mut ctx, 5, &|_| false);
    assert!(health(&list.objects[unit]) > hurt);

    // When the tunnel it came in by goes, it came in by the other.
    destroy_object(&mut list, &mut ctx, first).unwrap();
    assert_eq!(list.objects[unit].contained_by, Some(second));
    assert_eq!(inside(&ctx), [unit]);

    // It comes out of whichever it is told to.
    ai_exit(&mut list, &mut ctx, unit, module).unwrap();
    assert!(run(&mut list, &mut ctx, 30, &|l| l.objects[unit]
        .contained_by
        .is_none()));
    assert!(inside(&ctx).is_empty());
    assert_eq!(list.objects[unit].disabled_mask, 0);

    // Back in; the last tunnel going takes everyone inside with it.
    ai_enter(&mut list, &mut ctx, unit, module, second, source).unwrap();
    assert!(run(&mut list, &mut ctx, 900, &|l| l.objects[unit]
        .contained_by
        .is_some()));
    destroy_object(&mut list, &mut ctx, second).unwrap();
    assert!(inside(&ctx).is_empty());
    assert!(list.objects[unit].contained_by.is_none());
    assert!(ctx.players.players[1]
        .tunnel_system
        .as_ref()
        .unwrap()
        .tunnel_ids
        .is_empty());
    run(&mut list, &mut ctx, 2, &|_| false);
    assert_eq!(list.find(unit_id), None);
}

#[test]
fn a_team_shares_its_units_among_its_own_transports() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::AiStateId;
    use iron_dunes_logic::reinforce::do_create_reinforcements;
    use iron_dunes_logic::script_actions::do_load_all_transports;
    use iron_dunes_logic::team::CreateUnitsInfo;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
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
    let waypoints = [Waypoint {
        id: 1,
        name: b"Rally".to_vec(),
        location: [300.0, 300.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }];
    let walking = players.players[1].default_team.unwrap();
    let full = players.players[0].default_team.unwrap();
    let full_name = teams.prototypes[teams.teams[full].prototype].name.clone();
    let proto = teams.teams[full].prototype;
    let info = &mut teams.prototypes[proto].template;
    info.team_starts_full = true;
    info.units_info = vec![
        CreateUnitsInfo {
            min_units: 3,
            max_units: 3,
            unit_thing_name: b"Trooper".to_vec(),
        },
        CreateUnitsInfo {
            min_units: 1,
            max_units: 1,
            unit_thing_name: b"TroopTruck".to_vec(),
        },
    ];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    let (trooper, truck) = (
        data.things.find_index(b"Trooper").unwrap(),
        data.things.find_index(b"TroopTruck").unwrap(),
    );

    // Five walk toward the two trucks, whose two slots each leave one out.
    let trucks = [
        new_object(&mut list, &mut ctx, truck, Some(walking), 0).unwrap(),
        new_object(&mut list, &mut ctx, truck, Some(walking), 0).unwrap(),
    ];
    let mut troopers = Vec::new();
    for i in 0..5 {
        let made = new_object(&mut list, &mut ctx, trooper, Some(walking), 0).unwrap();
        set_position(&mut list, &ctx, made, [100.0 + 20.0 * i as f32, 100.0, 0.0]).unwrap();
        troopers.push(made);
    }
    set_position(&mut list, &ctx, trucks[0], [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, trucks[1], [200.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    do_load_all_transports(&mut list, &mut ctx, walking).unwrap();
    let goal_of = |list: &ObjectList, unit: usize| match &last_ai(&list.objects[unit])
        .machine
        .as_ref()
        .unwrap()
        .state
    {
        AiStateId::Enter(enter) => Some(enter.goal),
        _ => None,
    };
    let goals: Vec<_> = troopers.iter().map(|&t| goal_of(&list, t)).collect();
    let bound_for = |truck: usize| {
        let id = Some(list.objects[truck].id);
        goals.iter().filter(|&&goal| goal == id).count()
    };
    assert_eq!((bound_for(trucks[0]), bound_for(trucks[1])), (2, 2));
    assert_eq!(goals.iter().filter(|goal| goal.is_none()).count(), 1);

    // A team that starts full is simply put in, as far as there is room.
    do_create_reinforcements(&mut list, &mut ctx, &full_name, b"Rally").unwrap();
    let members = ctx.teams.teams[full].members.clone();
    let inside = members
        .iter()
        .filter(|&&m| list.objects[m].contained_by.is_some())
        .count();
    assert_eq!(members.len(), 4);
    assert_eq!(inside, 2);
}

#[test]
fn a_chinook_lands_for_a_rider_takes_off_and_keeps_an_order_until_it_has() {
    use iron_dunes_logic::ai::deliver::ai_exit;
    use iron_dunes_logic::ai::moving::{ai_enter, ai_move_to_position};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{ChinookFlightStatus, CommandSource, ModuleState};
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
    let airlifter = data.things.find_index(b"Airlifter").unwrap();
    let chinook = new_object(&mut list, &mut ctx, airlifter, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [150.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap()
    };
    let frame = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    frame(&mut list, &mut ctx);
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    // Someone wanting in has it land, on the first update after.
    let module = ai_of(&list, unit);
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        chinook,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Landed) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Landed)
    );
    assert!(!last_ai(&list.objects[chinook]).is_idle());
    let mut landed_when_entered = false;
    for _ in 0..600 {
        frame(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            landed_when_entered = true;
            break;
        }
    }
    assert!(landed_when_entered);
    // With nobody waiting, it takes off again.
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Flying) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    // Told to leave in the air, the rider has it land, and comes out on the
    // ground; the Chinook then takes off.
    let module = ai_of(&list, unit);
    ai_exit(&mut list, &mut ctx, unit, module).unwrap();
    for _ in 0..240 {
        frame(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_none() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, None);
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Flying) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    // An order on the ground waits for it to take off.
    let other = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    set_position(&mut list, &ctx, other, [50.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = ai_of(&list, other);
    ai_enter(
        &mut list,
        &mut ctx,
        other,
        module,
        chinook,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Landed) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Landed)
    );
    let module = ai_of(&list, chinook);
    let goal = [260.0, 200.0, 0.0];
    ai_move_to_position(
        &mut list,
        &mut ctx,
        chinook,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    assert!(last_ai(&list.objects[chinook]).chinook_pending.is_some());
    assert!(!last_ai(&list.objects[chinook]).is_idle());
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Flying) {
            break;
        }
    }
    frame(&mut list, &mut ctx);
    assert!(last_ai(&list.objects[chinook]).chinook_pending.is_none());
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
}

#[test]
fn a_computer_pilot_goes_for_a_vehicle_and_promotes_it() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::PlayerType;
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
    let pilot = data.things.find_index(b"Pilot").unwrap();
    let truck = data.things.find_index(b"PromotedTruck").unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    ctx.players.players[1].player_type = PlayerType::Computer;
    let unit = new_object(&mut list, &mut ctx, pilot, mine, 0).unwrap();
    let vehicle = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, vehicle, [280.0, 200.0, 0.0]).unwrap();
    pathfind::new_map(&mut list, &ctx);
    for _ in 0..600 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[vehicle].veterancy_level == 1 {
            break;
        }
    }
    assert_eq!(list.objects[vehicle].veterancy_level, 1);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_ne!(
        list.objects[unit].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
        0
    );
}

#[test]
fn an_unmanned_vehicle_is_disabled_and_neutral() {
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::script_actions::set_unmanned;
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
    let truck = data.things.find_index(b"TroopTruck").unwrap();
    let unit = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    pathfind::new_map(&mut list, &ctx);
    partition::update(&mut list, &mut ctx).unwrap();
    set_unmanned(&mut list, &mut ctx, unit).unwrap();
    const UNMANNED: u32 = 1 << 5;
    assert_ne!(list.objects[unit].disabled_mask & UNMANNED, 0);
    assert_eq!(
        Some(list.objects[unit].team),
        ctx.players.players[0].default_team
    );
}

#[test]
fn a_hijacker_may_enter_only_what_it_could_hijack() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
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
    let hijacker = data.things.find_index(b"Hijacker").unwrap();
    let truck = data.things.find_index(b"TroopTruck").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let unit = new_object(&mut list, &mut ctx, hijacker, theirs, 0).unwrap();
    let target = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [260.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let entering = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => matches!(ai.machine.as_ref().unwrap().state, AiStateId::Enter(_)),
        _ => false,
    };
    // Not its enemy, it could not hijack the truck, and has no slot in it.
    let source = CommandSource::Script;
    ai_enter(&mut list, &mut ctx, unit, module, target, source).unwrap();
    assert!(!entering(&list));
    // As its enemy, it could, so it may head for it.
    ctx.players.players[0]
        .relations
        .insert(1, Relationship::Enemies);
    ai_enter(&mut list, &mut ctx, unit, module, target, source).unwrap();
    assert!(entering(&list));
}

#[test]
fn a_tunnel_network_guard_returning_to_its_tunnel_goes_in_when_it_touches_it() {
    use iron_dunes_logic::ai::tunnel_guard::ai_guard_tunnel_network;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, GuardMode, ModuleState};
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
    let set_position = iron_dunes_logic::object::set_position;
    let warren = data.things.find_index(b"Warren").unwrap();
    let rat = data.things.find_index(b"TunnelRat").unwrap();
    let first = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let second = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, rat, mine, 0).unwrap();
    set_position(&mut list, &ctx, first, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, second, [600.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 108.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_guard_tunnel_network(
        &mut list,
        &mut ctx,
        unit,
        module,
        GuardMode::Normal,
        CommandSource::Script,
    )
    .unwrap();
    // `OpenContain::onCollide` takes a rider whose `getEnterTarget` is the
    // container; in `AI_GUARD_TUNNEL_NETWORK` that is the machine's goal
    // object, which the return stage's `AIEnterState` sets to the tunnel.
    // Touching the tunnel, it goes in on the first collision pass instead
    // of waiting for the enter state to reach the door.
    assert!(matches!(
        &list.objects[unit].modules[module].state,
        ModuleState::Ai(ai) if matches!(
            &ai.machine.as_ref().unwrap().state,
            AiStateId::Guard(state) if state.tunnel_network
        )
    ));
    // Without this the enter state walks it in some fifteen frames later.
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[unit].contained_by, Some(first));
}

#[test]
fn a_unit_guarding_a_tunnel_network_waits_inside_and_comes_out_for_its_nemesis() {
    use iron_dunes_logic::ai::tunnel_guard::ai_guard_tunnel_network;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage, ModuleState};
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
    // Wide enough that the far tunnel at x 600 is on the map: off it, an
    // object is in no partition cell and so shrouded for every player.
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![0; 81 * 41],
        boundaries: vec![(80, 40)],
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
    let warren = data.things.find_index(b"Warren").unwrap();
    let rat = data.things.find_index(b"TunnelRat").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let first = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let second = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, rat, mine, 0).unwrap();
    let raider = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, first, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, second, [600.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 160.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, raider, [600.0, 160.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_guard_tunnel_network(
        &mut list,
        &mut ctx,
        unit,
        module,
        GuardMode::Normal,
        CommandSource::Script,
    )
    .unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    for _ in 0..400 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    // It goes into the nearest tunnel, and stays guarding.
    assert_eq!(list.objects[unit].contained_by, Some(first));
    for _ in 0..30 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(list.objects[unit].contained_by, Some(first));
    let guard_state = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => match &ai.machine.as_ref().unwrap().state {
            AiStateId::Guard(state) => Some((
                state.stage,
                state.tunnel_network,
                state.attack.as_ref().map(|a| a.goal),
            )),
            _ => None,
        },
        _ => None,
    };
    assert_eq!(guard_state(&list), Some((GuardStage::Idle, true, None)));
    // An enemy hits the far tunnel: it comes out there, to attack.
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: Some(raider),
        amount: 1.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, second, &info).unwrap();
    let raider_id = list.objects[raider].id;
    for _ in 0..60 {
        step(&mut list, &mut ctx);
        if guard_state(&list).is_some_and(|(_, _, goal)| goal == Some(raider_id)) {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, None);
    assert!(list.objects[unit].position[0] > 500.0);
    let (_, _, goal) = guard_state(&list).unwrap();
    assert_eq!(goal, Some(raider_id));
    // With it dead, it goes back in by what is now the nearest.
    let kill = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, raider, &kill).unwrap();
    for _ in 0..400 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(second));
    assert!(guard_state(&list).is_some_and(|(_, tunnel, _)| tunnel));
}

#[test]
fn a_unit_guarding_inside_comes_out_in_a_hurry_for_its_tunnels_own_attack() {
    // `AITNGuardMachine::lookForInnerTarget` takes the tunnel's
    // `getAI()->getGoalObject()`, which for an armed tunnel attacking is its
    // victim; `AITNGuardIdleState::update` then calls `exitObjectInAHurry`,
    // whose `doQuickExit` follows [bone end, adjusted end] as the temporary
    // `AI_FOLLOW_EXITPRODUCTION_PATH` while the guard state stays current.
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::ai::tunnel_guard::ai_guard_tunnel_network;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage, ModuleState};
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
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    players.players[0]
        .relations
        .insert(1, Relationship::Enemies);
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
    let warren = data.things.find_index(b"ArmedWarren").unwrap();
    let rat = data.things.find_index(b"TunnelRat").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let tunnel = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, rat, mine, 0).unwrap();
    set_position(&mut list, &ctx, tunnel, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 240.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_module = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap()
    };
    let module = ai_module(&list, unit);
    ai_guard_tunnel_network(
        &mut list,
        &mut ctx,
        unit,
        module,
        GuardMode::Normal,
        CommandSource::Script,
    )
    .unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    for _ in 0..400 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(tunnel));
    for _ in 0..30 {
        step(&mut list, &mut ctx);
    }
    let machine = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => ai.machine.clone().unwrap(),
        _ => unreachable!(),
    };
    assert!(matches!(
        &machine(&list).state,
        AiStateId::Guard(state) if state.stage == GuardStage::Idle && state.tunnel_network
    ));
    // The tunnel's own weapon takes on an enemy; nothing hits the tunnel.
    let raider = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, raider, [260.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let tunnel_ai = ai_module(&list, tunnel);
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        tunnel,
        tunnel_ai,
        raider,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..60 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_none() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, None);
    let machine = machine(&list);
    // The guard state is still current, under the temporary exit path.
    assert!(matches!(
        &machine.state,
        AiStateId::Guard(state) if state.tunnel_network
    ));
    let temporary = machine.temporary.as_ref().expect("a temporary exit path");
    assert!(temporary.follow.is_some());
    assert!(!temporary.is_move_to && !temporary.busy);
    assert_eq!(machine.goal_path.len(), 2);
}

#[test]
fn a_helix_arms_its_riders_for_garrison_and_lets_them_go_when_it_dies() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, ModuleState};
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
    let copter = data.things.find_index(b"Copter").unwrap();
    let helix = new_object(&mut list, &mut ctx, copter, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, helix, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [150.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        helix,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..600 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    const GARRISONED: u32 = 1;
    const HELD: u32 = 1 << 3;
    assert_eq!(list.objects[unit].contained_by, Some(helix));
    assert_ne!(list.objects[unit].disabled_mask & HELD, 0);
    assert_ne!(list.objects[unit].weapon_bonus_condition & GARRISONED, 0);
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, helix, &info).unwrap();
    assert_eq!(list.objects[unit].contained_by, None);
    assert_eq!(list.objects[unit].disabled_mask & HELD, 0);
    assert_eq!(list.objects[unit].weapon_bonus_condition & GARRISONED, 0);
    // A destroyed helix takes those inside with it.
    let helix = new_object(&mut list, &mut ctx, copter, mine, 0).unwrap();
    set_position(&mut list, &ctx, helix, [300.0, 300.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, helix).unwrap();
    assert_ne!(
        list.objects[helix].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
        0
    );
}

#[test]
fn a_garrison_that_does_not_enclose_keeps_riders_at_its_stations() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, ModuleState};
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
    let (mine, _theirs) = (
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
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let lookout = data.things.find_index(b"Lookout").unwrap();
    let building = new_object(&mut list, &mut ctx, lookout, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, building, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [120.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..600 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(building));
    // It stays where it stood, in sight, until it has a station.
    assert_ne!(list.objects[unit].position, [200.0, 200.0, 0.0]);
    update_objects(&mut list, &mut ctx).unwrap();
    let garrison = list.objects[building]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
        .unwrap();
    let ModuleState::Garrison(state) = &mut list.objects[building].modules[garrison].state else {
        unreachable!();
    };
    assert!(state.stations_loaded);
    // The test has no art, so it gives the building a station once its
    // garrisoned model has been seen: `monitorConditionChanges` redeploys
    // the riders, reloading the stations, whenever the model changes.
    let garrisoned = state.condition_state;
    assert_ne!(garrisoned, 0);
    state.stations = vec![([230.0, 200.0, 30.0], 0)];
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(list.objects[unit].position, [230.0, 200.0, 30.0]);
    // Any other model seen next reloads them from the art: none.
    let ModuleState::Garrison(state) = &mut list.objects[building].modules[garrison].state else {
        unreachable!();
    };
    state.condition_state = 0;
    update_objects(&mut list, &mut ctx).unwrap();
    let ModuleState::Garrison(state) = &list.objects[building].modules[garrison].state else {
        unreachable!();
    };
    assert!(state.stations.is_empty());
    assert_eq!(state.condition_state, garrisoned);
    // Dead, it leaves, down on the ground.
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, unit, &info).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[unit].contained_by, None);
    assert_eq!(list.objects[unit].position[2], 0.0);
}

#[test]
fn a_unit_enters_a_garrison_and_the_building_joins_its_player() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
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
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let house = data.things.find_index(b"CivilianHouse").unwrap();
    let building = new_object(&mut list, &mut ctx, house, theirs, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let other = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, building, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, other, [100.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap()
    };
    let module = ai_of(&list, unit);
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    assert!(matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Enter(_)
    ));
    let original_team = list.objects[building].team;
    for _ in 0..600 {
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    // Inside it is held at the center, and the building joins its player.
    assert_eq!(list.objects[unit].contained_by, Some(building));
    assert_eq!(list.objects[unit].position[0], 200.0);
    assert_ne!(list.objects[unit].disabled_mask & (1 << 3), 0);
    assert_eq!(list.objects[building].team, mine.unwrap());
    update_objects(&mut list, &mut ctx).unwrap();
    assert!(matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Idle
    ));
    // With no room, another does not even set out.
    let module = ai_of(&list, other);
    ai_enter(
        &mut list,
        &mut ctx,
        other,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    assert!(matches!(
        last_ai(&list.objects[other])
            .machine
            .as_ref()
            .unwrap()
            .state,
        AiStateId::Idle
    ));
    // The last rider gone, the building goes back to its team.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, unit).unwrap();
    assert_eq!(list.objects[building].team, original_team);
}

#[test]
fn a_reinforcement_team_arrives_on_foot_or_is_carried_and_let_out() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::reinforce::do_create_reinforcements;
    use iron_dunes_logic::team::CreateUnitsInfo;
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
    // Across the rows the members stand in, and each team from its own place,
    // or the trucks' paths would send those standing in their way aside.
    let waypoint = |id: u32, name: &[u8], x: f32, y: f32| Waypoint {
        id,
        name: name.to_vec(),
        location: [x, y, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    };
    let waypoints = [
        waypoint(1, b"Start", 200.0, 100.0),
        waypoint(2, b"Rally", 200.0, 300.0),
        waypoint(3, b"Dock", 400.0, 100.0),
    ];
    let on_foot = players.players[0].default_team.unwrap();
    let carried = players.players[1].default_team.unwrap();
    let (on_foot_name, carried_name) = (
        teams.prototypes[teams.teams[on_foot].prototype]
            .name
            .clone(),
        teams.prototypes[teams.teams[carried].prototype]
            .name
            .clone(),
    );
    let troopers = vec![CreateUnitsInfo {
        min_units: 3,
        max_units: 3,
        unit_thing_name: b"Trooper".to_vec(),
    }];
    for (team, transport, start) in [
        (on_foot, &b""[..], &b"Start"[..]),
        (carried, &b"TroopTruck"[..], &b"Dock"[..]),
    ] {
        let proto = teams.teams[team].prototype;
        let info = &mut teams.prototypes[proto].template;
        info.units_info = troopers.clone();
        info.transport_unit_type = transport.to_vec();
        info.start_reinforce_waypoint = start.to_vec();
        info.transports_exit = true;
        teams.teams[team].active = false;
    }
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    update_objects(&mut list, &mut ctx).unwrap();
    // No such waypoint or team does nothing.
    do_create_reinforcements(&mut list, &mut ctx, b"Nobody", b"Rally").unwrap();
    do_create_reinforcements(&mut list, &mut ctx, &on_foot_name, b"Nowhere").unwrap();
    assert!(ctx.teams.teams[on_foot].members.is_empty());
    // On foot, the team is active at once and walks from the origin.
    do_create_reinforcements(&mut list, &mut ctx, &on_foot_name, b"Rally").unwrap();
    assert!(ctx.teams.teams[on_foot].active);
    let walkers = ctx.teams.teams[on_foot].members.clone();
    assert_eq!(walkers.len(), 3);
    assert!(walkers.iter().all(|&w| list.objects[w].position[1] < 150.0));
    // Carried, two trucks are needed for three troopers, the second made at
    // the destination, and the team is not active until they let them out.
    do_create_reinforcements(&mut list, &mut ctx, &carried_name, b"Rally").unwrap();
    assert!(!ctx.teams.teams[carried].active);
    let members = ctx.teams.teams[carried].members.clone();
    let truck = ctx.things.find_index(b"TroopTruck").unwrap();
    let is_truck = |list: &ObjectList, m: usize| list.objects[m].template == truck;
    let trucks: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&m| is_truck(&list, m))
        .collect();
    let riders: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&m| !is_truck(&list, m))
        .collect();
    assert_eq!((trucks.len(), riders.len()), (2, 3));
    assert!(riders
        .iter()
        .all(|&r| list.objects[r].contained_by.is_some()));
    let mut activated = false;
    for _ in 0..1500 {
        update_objects(&mut list, &mut ctx).unwrap();
        activated |= ctx.teams.teams[carried].active;
    }
    assert!(activated);
    for walker in walkers {
        assert!(list.objects[walker].position[1] > 250.0);
    }
    // Their riders are out at the rally, and the trucks left and were deleted.
    for rider in riders {
        let o = &list.objects[rider];
        assert!(o.contained_by.is_none(), "{:?}", o.position);
        assert!(o.position[1] > 200.0, "{:?}", o.position);
    }
    let left = ctx.teams.teams[carried]
        .members
        .iter()
        .filter(|&&m| is_truck(&list, m))
        .count();
    assert_eq!(left, 0);
}

#[test]
fn a_scripted_assault_transport_forgets_its_members_and_walks_its_path() {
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
    let thing = data.things.find_index(b"AssaultRoller").unwrap();
    let unit = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let module = pathfind::ai_module(&list, unit).unwrap();
    let members = |list: &ObjectList| {
        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!();
        };
        state.assault_transport.as_ref().unwrap().members.len()
    };
    assert_eq!(members(&list), 2);
    // A script's order resets it: its riders are no longer members, until
    // its next update takes them on again.
    ai_follow_waypoint_path(&mut list, &mut ctx, unit, module, 0, CommandSource::Script).unwrap();
    assert_eq!(members(&list), 0);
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
fn a_hurt_computer_soldier_heads_into_a_heal_pad() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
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
    let pad_template = data.things.find_index(b"HealPad").unwrap();
    let soldier_template = data.things.find_index(b"HurtSoldier").unwrap();
    let pad = new_object(&mut list, &mut ctx, pad_template, player, 0).unwrap();
    let soldier = new_object(&mut list, &mut ctx, soldier_template, player, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, pad, [205.0, 205.0, 0.0]).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, soldier, [105.0, 205.0, 0.0]).unwrap();
    let module = pathfind::ai_module(&list, soldier).unwrap();
    let ai = |list: &ObjectList| -> AiState {
        match &list.objects[soldier].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };

    // Its first scan, on frame 1, enters the pad, ignored as an obstacle
    // and heading for its position; the path follows that frame.
    let pad_id = list.objects[pad].id;
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list);
    let machine = state.machine.as_ref().unwrap();
    let AiStateId::Enter(enter) = &machine.state else {
        panic!("not entering: {:?}", machine.state);
    };
    assert_eq!(enter.goal, pad_id);
    assert_eq!(enter.move_to.goal_position, [205.0, 205.0, 0.0]);
    assert!(!enter.move_to.adjusts_destination);
    assert_eq!(machine.goal_position, [205.0, 205.0, 0.0]);
    assert_eq!(state.ignore_obstacle, pad_id);
    assert_eq!(state.last_command_source, CommandSource::Ai);
    assert!(state.is_moving() && state.path.is_some());
    let current = state.current_locomotor.unwrap();
    assert_ne!(
        state.locomotor_set.locomotors[current].flags
            & iron_dunes_logic::locomotor::ALLOW_INVALID_POSITION,
        0
    );

    // A pad being sold turns it away: it goes idle, no longer ignoring the
    // pad, and may stand only where it may.
    list.objects[pad].status |= 1 << 19;
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");
    let state = ai(&list);
    assert!(state.is_idle() && !state.is_moving());
    assert_eq!(state.ignore_obstacle, 0);
    assert_eq!(
        state.locomotor_set.locomotors[current].flags
            & iron_dunes_logic::locomotor::ALLOW_INVALID_POSITION,
        0
    );
}

#[test]
fn a_dead_transport_kills_a_rider_who_cannot_leave_and_lets_it_out() {
    let seen = std::cell::Cell::new(None);
    run_frames(b"Hearse", 6, |list, _, _| {
        if let Some(rider) = list.objects.get(1) {
            seen.set(Some((
                rider.contained_by,
                rider.effectively_dead,
                rider.disabled_mask,
                rider.status & (1 << 22 | 1 << 4),
                rider.position,
                list.partition.data[1].is_some(),
            )));
        }
    })
    .unwrap();
    let (contained_by, dead, disabled, status, position, registered) = seen.get().unwrap();
    assert_eq!(contained_by, None);
    // It has no AI, so it cannot get out alive.
    assert!(dead);
    assert_eq!(disabled, 0);
    assert_eq!(status, 0);
    assert!(registered);
    // Scattered to within half again the transport's radius.
    let reach = (position[0] * position[0] + position[1] * position[1]).sqrt();
    assert!((10.0..=15.0).contains(&reach), "{reach}");
}

#[test]
fn a_hurt_unit_looks_for_a_heal_pad_between_its_scan_frames() {
    use iron_dunes_logic::player::PlayerType;
    let scans = |player_type| {
        let next = std::cell::RefCell::new(Vec::new());
        run_frames_with(
            b"Medic",
            10,
            |players| players.players[1].player_type = player_type,
            |list, made, _| {
                let o = &list.objects[made];
                next.borrow_mut().push(
                    o.modules
                        .iter()
                        .find_map(|m| match m.state {
                            ModuleState::AutoFindHealing { next_scan_frames } => {
                                Some(next_scan_frames)
                            }
                            _ => None,
                        })
                        .unwrap(),
                );
            },
        )
        .unwrap();
        next.into_inner()
    };
    // A human player's never scans.
    assert_eq!(scans(PlayerType::Human), [0; 11]);
    // A computer player's scans on frame 1, then every fourth frame (its 3
    // frames between); at half health it looks for a heal pad, finding
    // none.
    assert_eq!(
        scans(PlayerType::Computer),
        [0, 0, 3, 2, 1, 0, 3, 2, 1, 0, 3]
    );
}

#[test]
fn an_assault_transport_with_a_container_takes_later_occupants_as_new_members() {
    for (name, latched) in [(&b"Assault"[..], false), (b"AssaultBay", true)] {
        run_frames(name, 5, |list, made, frame| {
            let state = last_ai(&list.objects[made]);
            let transport = state.assault_transport.as_ref().unwrap();
            assert_eq!(
                transport.new_occupants_are_new_members,
                latched && frame > 1
            );
            assert!(transport.members.is_empty());
        })
        .unwrap();
    }
}

#[test]
fn an_assault_transports_passengers_become_members_allowed_to_chase() {
    run_frames(b"AssaultLoaded", 4, |list, made, frame| {
        // The contain's first update, after the AI's, makes the payload,
        // so the AI's next finds them after its first pass, as new.
        if frame < 3 {
            return;
        }
        let state = last_ai(&list.objects[made]);
        let transport = state.assault_transport.as_ref().unwrap();
        assert_eq!(transport.members.len(), 2);
        for member in &transport.members {
            assert!(!member.healing);
            assert!(member.new_member);
            let rider = list.find(member.id).unwrap();
            assert_eq!(list.objects[rider].contained_by, Some(made));
            assert!(last_ai(&list.objects[rider]).allowed_to_chase);
        }
    })
    .unwrap();
}

#[test]
fn a_tunnel_puts_its_spawns_out_at_its_exit() {
    let art = art_of(
        "burrow",
        w3d_model(
            "BURROW",
            &[("EXITSTART", [8.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0])],
        ),
    );
    art.borrow_mut().standard_public_bones = vec![b"ExitStart".to_vec(), b"ExitEnd".to_vec()];
    let bit = |name| {
        let names = iron_dunes_data::module::MODEL_CONDITION_NAMES;
        1u128 << names.iter().position(|&n| n == name).unwrap()
    };
    let (opening, closing) = (bit("DOOR_1_OPENING"), bit("DOOR_1_CLOSING"));
    run_frames_with_art(
        b"Burrow",
        130,
        |_| {},
        Some(&art),
        |list, made, frame| {
            let o = &list.objects[made];
            let module = o
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::Spawn(_)))
                .unwrap();
            let ModuleState::Spawn(spawn) = &o.modules[module].state else {
                unreachable!()
            };
            // Through the tunnel's one door, always free: the first slave
            // by the first check, on frame 1, the second (whose time is
            // its index) half a second on.
            let made_by = match frame {
                0..=1 => 0,
                2..=16 => 1,
                _ => 2,
            };
            assert_eq!(spawn.spawn_ids.len(), made_by, "frame {frame}");
            for id in &spawn.spawn_ids {
                let mole = &list.objects[list.find(*id).unwrap()];
                assert_eq!(mole.position, [8.0, 0.0, 1.0]);
                assert_eq!(mole.orientation, 0.0);
                assert_eq!(mole.producer, o.id);
                assert_eq!(mole.contained_by, None);
            }
            // The door opens as each leaves and closes 90 frames after
            // the last, counting that frame (the tunnel updates after its
            // spawner).
            let door = match frame {
                0..=1 => 0,
                2..=105 => opening,
                _ => closing,
            };
            assert_eq!(o.module_conditions, door, "frame {frame}");
        },
    )
    .unwrap();
}

#[test]
fn a_tunnels_spawn_with_an_ai_follows_its_exit_path() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let burrow = data.things.find_index(b"GuardedBurrow").unwrap();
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
    let made = new_object(&mut list, &mut ctx, burrow, player, 0).unwrap();
    set_position(&mut list, &ctx, made, [100.0, 100.0, 0.0]).unwrap();
    // Frames 0 and 1; the first check, on frame 1, makes the guard.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let tunnel = list.objects[made].id;
    let guard = list
        .objects
        .iter()
        .position(|o| o.producer == tunnel)
        .unwrap();
    let ai = last_ai(&list.objects[guard]);
    // Without art, both exit bones are the tunnel's position, where the
    // guard can stand.
    let end = list.objects[made].position;
    let machine = ai.machine.as_ref().unwrap();
    assert_eq!(list.objects[guard].position, end);
    assert_eq!(machine.goal_path, [end, end]);
    let AiStateId::FollowPath(state) = &machine.state else {
        panic!("{:?}", machine.state);
    };
    assert!(!state.exit_production);
    assert_eq!((state.index, state.retry_count), (0, 10));
    // The move's entry, adjusting the destination as the state was made
    // to, heads for the first point's cell's center.
    assert_eq!(state.move_to.goal_position, [105.0, 105.0, 0.0]);
    // Another point follows the first, at no distance: it goes no
    // further, and adjusts no more.
    assert!(!state.move_to.adjusts_destination);
    assert_eq!(ai.path_extra_distance, 0.0);
    assert_eq!(ai.ignore_obstacle, tunnel);
    assert_eq!(ai.ignore_collisions_until, 1 + 30);
    assert_eq!(ai.last_command_source, CommandSource::Ai);
    // Its path, asked for as the final goal, is found on frame 1.
    assert!(ai.is_final_goal);
    assert!(ai.path.is_some());
    // Out of the tunnel the guard is selectable again.
    assert_eq!(list.objects[guard].status & 1 << 4, 0);
}

#[test]
fn tunnels_join_their_players_tunnel_system() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Tunnel").unwrap();
    let neutral = players.players[0].default_team;
    let player = players.players[1].default_team;
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    let ids: Vec<u32> = (0..2)
        .map(|_| {
            let made = new_object(&mut list, &mut ctx, template, player, 0).unwrap();
            list.objects[made].id
        })
        .collect();
    new_object(&mut list, &mut ctx, template, neutral, 0).unwrap();
    // The neutral player, made by init alone, has no tunnel system.
    assert_eq!(
        players.players[1]
            .tunnel_system
            .as_ref()
            .map(|t| &t.tunnel_ids),
        Some(&ids)
    );
    assert_eq!(players.players[0].tunnel_system, None);
}

#[test]
fn a_chinook_told_to_combat_drop_flies_over_the_roof_and_a_rappeller_comes_down() {
    use iron_dunes_logic::ai::combat_drop::ai_rappel_into;
    use iron_dunes_logic::command_button::do_command_button_at_object;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, ChinookFlightStatus, CommandSource};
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
    let lifter = data.things.find_index(b"DropLifter").unwrap();
    let bunker = data.things.find_index(b"DropBunker").unwrap();
    let rappeller = data.things.find_index(b"Rappeller").unwrap();
    let chinook = new_object(&mut list, &mut ctx, lifter, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let target = new_object(&mut list, &mut ctx, bunker, neutral, 0).unwrap();
    set_position(&mut list, &ctx, chinook, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [300.0, 200.0, 0.0]).unwrap();
    let frame = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    frame(&mut list, &mut ctx);
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    let button = data.commands.find_button(b"Command_CombatDrop").unwrap();
    do_command_button_at_object(
        &mut list,
        &mut ctx,
        chinook,
        button,
        target,
        CommandSource::Script,
    )
    .unwrap();
    let state = |list: &ObjectList, o: usize| {
        last_ai(&list.objects[o])
            .machine
            .as_ref()
            .unwrap()
            .state
            .clone()
    };
    assert!(matches!(
        state(&list, chinook),
        AiStateId::ChinookMoveToBuilding(_)
    ));
    let mut highest: f32 = 0.0;
    for _ in 0..600 {
        frame(&mut list, &mut ctx);
        highest = highest.max(list.objects[chinook].position[2]);
        if !matches!(state(&list, chinook), AiStateId::ChinookMoveToBuilding(_)) {
            break;
        }
    }
    // Over the roof, near five above its twenty, rather than at its usual ten.
    let [x, _, z] = list.objects[chinook].position;
    assert!((x - 300.0).abs() < 20.0, "at {x}");
    assert!(highest > 20.0 && z > 20.0, "at {z}");
    // No art, no ropes: the drop ends at once, and it flies on.
    assert_eq!(state(&list, chinook), AiStateId::Idle);
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    assert_eq!(list.objects[chinook].disabled_mask, 0);
    // A rappeller let down on its own comes to the ground at its pace.
    let unit = new_object(&mut list, &mut ctx, rappeller, mine, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 100.0, 60.0]).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_rappel_into(
        &mut list,
        &mut ctx,
        unit,
        module,
        None,
        [100.0, 100.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    assert!(matches!(state(&list, unit), AiStateId::Rappel(_)));
    let mut frames = 0;
    while list.objects[unit].position[2] > 0.0 && frames < 300 {
        frame(&mut list, &mut ctx);
        frames += 1;
    }
    frame(&mut list, &mut ctx);
    assert_eq!(list.objects[unit].position[2], 0.0);
    assert!(frames > 2, "{frames}");
    assert_eq!(state(&list, unit), AiStateId::Idle);
}

#[test]
fn a_passenger_of_an_open_transport_shoots_from_inside_it() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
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
    let bus = data.things.find_index(b"OpenBus").unwrap();
    let bunker = data.things.find_index(b"DropBunker").unwrap();
    let bus = new_object(&mut list, &mut ctx, bus, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let target = new_object(&mut list, &mut ctx, bunker, neutral, 0).unwrap();
    set_position(&mut list, &ctx, bus, [100.0, 200.0, 0.0]).unwrap();
    // Straight ahead of where the rider sits, as it cannot turn.
    set_position(&mut list, &ctx, target, [150.0, 205.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    // The payload comes on the transport's first update.
    step(&mut list, &mut ctx);
    step(&mut list, &mut ctx);
    let rider = (0..list.objects.len())
        .find(|&o| list.objects[o].contained_by == Some(bus))
        .expect("a passenger");
    let module = list.objects[rider]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        rider,
        module,
        target,
        1,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..90 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(list.objects[rider].contained_by, Some(bus));
    assert!(iron_dunes_logic::body::health(&list.objects[target]) < 100.0);
}

#[test]
fn a_garrisoned_rider_shoots_from_the_fire_point_nearest_its_victim() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::ai::moving::ai_enter;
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
    let house = data.things.find_index(b"CivilianHouse").unwrap();
    let grenadier = data.things.find_index(b"Grenadier").unwrap();
    let bunker = data.things.find_index(b"DropBunker").unwrap();
    let neutral = ctx.players.players[0].default_team;
    let building = new_object(&mut list, &mut ctx, house, neutral, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, grenadier, mine, 0).unwrap();
    let target = new_object(&mut list, &mut ctx, bunker, neutral, 0).unwrap();
    set_position(&mut list, &ctx, building, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [270.0, 200.0, 0.0]).unwrap();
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
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..600 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(building));
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        unit,
        module,
        target,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let at_point = |list: &ObjectList| {
        list.objects[building]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Garrison(g) => g.points.as_ref().map(|p| {
                    p.data
                        .iter()
                        .flatten()
                        .any(|d| d.object == list.objects[unit].id)
                }),
                _ => None,
            })
    };
    let mut seen_at_point = false;
    for _ in 0..120 {
        step(&mut list, &mut ctx);
        seen_at_point |= at_point(&list) == Some(true);
        if iron_dunes_logic::body::health(&list.objects[target]) < 100.0 {
            break;
        }
    }
    // It took a fire point to shoot from, and hit, without leaving.
    assert!(seen_at_point);
    assert!(iron_dunes_logic::body::health(&list.objects[target]) < 100.0);
    assert_eq!(list.objects[unit].contained_by, Some(building));
}
