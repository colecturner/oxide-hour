//! Aircraft: jets taxiing, parking, landing and taking off, flight decks,
//! Chinooks in flight, circling and delivery aircraft, cargo drops, and attack
//! runs past or towards a victim.

use super::*;

#[test]
fn a_jet_taxis_once_its_ai_enters_the_idle_state() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Jet").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(3);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 3,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 10,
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
    let index = new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    // The normal (hover) locomotor, then the AI machine's four idle offsets
    // (the three attack-move sub-machines', then its own), then the taxiing
    // (feet) locomotor.
    let pi = std::f32::consts::PI;
    let locomotor = |expected: &mut Random| {
        expected.real_f32(-pi / 6.0, pi / 6.0);
        expected.real_f32(0.8, 1.2);
        expected.inclusive_i32(0, 1);
    };
    locomotor(&mut expected);
    let attack_move = expected.inclusive_i32(0, 60) as u16;
    let follow_team = expected.inclusive_i32(0, 60) as u16;
    let follow_individuals = expected.inclusive_i32(0, 60) as u16;
    let offset = expected.inclusive_i32(0, 60) as u16;
    locomotor(&mut expected);
    assert_eq!(random, expected);

    let state = ai(&list.objects[index], 4);
    assert_eq!(state.current_locomotor_set, Some(5));
    assert_eq!(state.locomotor_set.locomotors.len(), 1);
    // GROUND only: the hover surfaces were cleared with the normal set.
    assert_eq!(state.locomotor_set.valid_surfaces, 0b1);
    assert_eq!(state.locomotor_set.locomotors[0].donut_timer, 78);
    let machine = state.machine.as_ref().unwrap();
    assert_eq!(machine.attack_move_idle_sleep_offset, attack_move);
    assert_eq!(machine.attack_follow_team_idle_sleep_offset, follow_team);
    assert_eq!(
        machine.attack_follow_individuals_idle_sleep_offset,
        follow_individuals
    );
    assert_eq!(machine.idle_initial_sleep_offset, offset);
    assert_eq!(state.next_mood_check_time, 13);
}

#[test]
fn a_chinook_in_flight_moves_as_it_is_told() {
    use oxide_hour_logic::ai::moving::ai_move_to_position;
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::{CommandSource, ModuleState};
    use oxide_hour_logic::terrain::Terrain;
    use oxide_hour_logic::{partition, pathfind};
    use oxide_hour_map::height_map::WorldHeightMap;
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
    let launcher = data.things.find_index(b"Lifter").unwrap();
    let unit = new_object(&mut list, &mut ctx, launcher, mine, 0).unwrap();
    let at = [100.0, 100.0, 0.0];
    oxide_hour_logic::object::set_position(&mut list, &ctx, unit, at).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let goal = [200.0, 100.0, 0.0];
    ai_move_to_position(
        &mut list,
        &mut ctx,
        unit,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..30 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[unit].position[0] > 100.0);
}

#[test]
fn a_jet_placed_on_the_map_may_fly_and_returns_to_base_when_idle() {
    run_frames(b"Fighter", 40, |list, made, frame| {
        let o = &list.objects[made];
        let state = last_ai(o);
        let jet = state.jet.clone().unwrap();
        if frame <= 1 {
            // Taxiing as made.
            assert!(!jet.allow_air_loco);
            assert_eq!(state.current_locomotor_set, Some(5));
        } else {
            // No producer: its own position, flying on its normal set, and
            // back to base 30 frames after its first update, its timer
            // stopped as it goes.
            let return_to_base_frame = if frame <= 31 { 31 } else { 0 };
            if frame > 31 {
                assert!(state.is_moving);
            }
            assert!(jet.allow_air_loco);
            assert!(jet.has_producer_location);
            assert_eq!(jet.producer_location, o.position);
            assert_eq!(jet.return_to_base_frame, return_to_base_frame);
            assert_eq!(state.current_locomotor_set, Some(0));
        }
    })
    .unwrap();
}

#[test]
fn a_jet_on_a_flight_deck_taxis_and_heals_there() {
    use oxide_hour_logic::body::health;
    let last = std::cell::Cell::new(0.0);
    run_frames(b"DeckCarrier", 20, |list, made, frame| {
        let id = list.objects[made].id;
        let Some(jet) = list.objects.iter().position(|o| o.producer == id) else {
            assert!(frame < 5, "no jet by frame {frame}");
            return;
        };
        let o = &list.objects[jet];
        let state = last_ai(o);
        // Its space reserved, it may not fly, whatever it is told.
        assert!(!state.jet.as_ref().unwrap().allow_air_loco);
        assert_eq!(state.current_locomotor_set, Some(5));
        // 30 a second, each fifth of a second, while it idles.
        let gained = health(o) - last.get();
        assert!(gained == 0.0 || gained == 6.0 || last.get() == 0.0);
        last.set(health(o));
    })
    .unwrap();
    assert!(last.get() >= 56.0 && last.get() < 80.0, "{}", last.get());
}

#[test]
fn a_jet_lands_at_an_allied_airfield_parks_and_takes_off_when_told() {
    use oxide_hour_logic::ai::moving::ai_move_to_position;
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::{AiStateId, CommandSource};
    use oxide_hour_logic::terrain::Terrain;
    use oxide_hour_logic::{partition, pathfind};
    use oxide_hour_map::height_map::WorldHeightMap;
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
    let strip = data.things.find_index(b"AirStrip").unwrap();
    let fighter = data.things.find_index(b"Raptor").unwrap();
    let airfield = new_object(&mut list, &mut ctx, strip, team, 0).unwrap();
    let jet = new_object(&mut list, &mut ctx, fighter, team, 0).unwrap();
    let set_position = oxide_hour_logic::object::set_position;
    set_position(&mut list, &ctx, airfield, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, jet, [120.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let mut seen = Vec::new();
    let mut parked_on = None;
    let airfield_id = list.objects[airfield].id;
    for frame in 0..2400 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[jet]);
        let name = match &state.machine.as_ref().unwrap().state {
            AiStateId::Idle => "idle",
            AiStateId::ReturningForLanding(_) => "returning",
            AiStateId::AwaitingRunway { landing: true } => "awaiting",
            AiStateId::JetFlight(_) => "landing",
            AiStateId::Taxi(_) => "taxi",
            AiStateId::ParkOrient => "orient",
            AiStateId::ReloadAmmo { .. } => "reload",
            other => panic!("{other:?}"),
        };
        if seen.last() != Some(&name) {
            seen.push(name);
        }
        if name == "idle" && seen.len() > 1 && !state.jet.as_ref().unwrap().allow_air_loco {
            parked_on = Some(frame);
            break;
        }
    }
    assert!(parked_on.is_some(), "{seen:?}");
    assert_eq!(
        seen,
        [
            "idle",
            "returning",
            "awaiting",
            "landing",
            "taxi",
            "orient",
            "reload",
            "idle"
        ]
    );
    assert_eq!(list.objects[jet].producer, airfield_id);
    let jet_id = list.objects[jet].id;
    let held = |list: &ObjectList| {
        list.objects[airfield]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::ParkingPlace(state) => Some(state.clone()),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(held(&list).spaces[0].object_in_space, jet_id);
    assert_eq!(held(&list).runways[0].in_use_by, 0);

    // Told to move, it keeps the command for after it has taken off.
    let module = list.objects[jet]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let goal = [400.0, 200.0, 0.0];
    ai_move_to_position(
        &mut list,
        &mut ctx,
        jet,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    let jet_state = last_ai(&list.objects[jet]).jet.clone().unwrap();
    assert!(jet_state.has_pending_command);
    assert!(jet_state.takeoff_in_progress);
    let mut moved = false;
    for _ in 0..600 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[jet]);
        if matches!(state.machine.as_ref().unwrap().state, AiStateId::MoveTo(_)) {
            moved = true;
            break;
        }
    }
    assert!(moved);
    let jet_state = last_ai(&list.objects[jet]).jet.clone().unwrap();
    assert!(jet_state.allow_air_loco && !jet_state.has_pending_command);
    // It keeps its space while airborne, by default.
    assert_eq!(held(&list).spaces[0].object_in_space, jet_id);
}

#[test]
fn a_winged_unit_above_the_terrain_circles_its_position() {
    // Lifted off, it flies at its least speed (a unit a frame, or up to
    // twice that on diagonals, where retail's forward speed reads low) and
    // keeps turning.
    let last = std::cell::Cell::new(0.0);
    run_frames(b"Glider", 60, |list, made, frame| {
        let o = &list.objects[made];
        let p = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Physics(p) => Some(p.as_ref().clone()),
                _ => None,
            })
            .unwrap();
        if frame == 0 {
            assert_eq!(o.position, [0.0, 0.0, 0.0]);
        }
        if frame > 30 {
            let speed = (p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]).sqrt();
            assert!((0.9..2.2).contains(&speed), "speed {speed} on {frame}");
            assert_ne!(o.orientation, last.get(), "turning on {frame}");
        }
        last.set(o.orientation);
    })
    .unwrap();
}

#[test]
fn an_idle_delivery_aircraft_dives_only_at_the_origin() {
    use oxide_hour_logic::ai::deliver::DiveState;
    // Made at the origin, where its target is until a delivery. Retail's
    // m_diveState is pre-dive as constructed, then one branch runs each
    // update: frame 1 enters the dive and sets precise Z, frame 2 ends it
    // and clears precise Z, and later frames stay post-dive.
    run_frames(b"Cargo", 4, |list, made, frame| {
        let state = last_ai(&list.objects[made]);
        let current = state.current_locomotor.expect("a current locomotor");
        let precise = state.locomotor_set.locomotors[current].flags & PRECISE_Z_POS != 0;
        let (expected_dive, expected_precise) = match frame {
            // The object's first AI update is scheduled for frame 1, so the
            // check after the frame-0 step still sees the constructed state.
            0 | 1 => (DiveState::Pre, false),
            2 => (DiveState::Diving, true),
            _ => (DiveState::Post, false),
        };
        assert_eq!(state.deliver_dive_state, expected_dive, "frame {frame}");
        assert_eq!(precise, expected_precise, "frame {frame} precise Z");
        assert!(state.deliver.is_none(), "frame {frame} stored a delivery");
    })
    .unwrap();
}

#[test]
fn a_cargo_plane_drops_its_crates_on_parachutes_to_the_ground() {
    const DESTROYED: u128 = 1 << 1;
    const HELD: u32 = 1 << 3;
    run_frames(b"DropSite", 590, |list, _, frame| {
        let (plane, crates, chutes) = (1, [2, 4], [3, 5]);
        if frame == 310 {
            // Half again its delivery distance back from the target, at
            // its height, holding each chute with its crate.
            let at = list.objects[plane].position;
            assert!(at[0] < -60.0 && at[2] > 90.0);
            for (c, chute) in crates.into_iter().zip(chutes) {
                assert_eq!(list.objects[chute].contained_by, Some(plane));
                assert_eq!(list.objects[c].contained_by, Some(chute));
                assert_ne!(list.objects[c].disabled_mask & HELD, 0);
            }
        }
        if frame == 400 {
            // All dropped, the plane has left; off the map at once without
            // terrain. The chutes have opened, and have flown to the target.
            assert_ne!(list.objects[plane].status & DESTROYED, 0);
            for (c, chute) in crates.into_iter().zip(chutes) {
                let o = &list.objects[chute];
                assert_eq!(o.contained_by, None);
                assert!(o.position[0].abs() < 10.0 && o.position[2] > 10.0);
                assert_eq!(list.objects[c].contained_by, Some(chute));
            }
        }
        if frame == 590 {
            // Landed, each crate let go, its chute dead.
            for (c, chute) in crates.into_iter().zip(chutes) {
                assert_ne!(list.objects[chute].status & DESTROYED, 0);
                let o = &list.objects[c];
                assert_eq!(o.contained_by, None);
                assert_eq!(o.disabled_mask & HELD, 0);
                assert!(o.position[0].abs() < 10.0 && o.position[2].abs() < 1.0);
            }
        }
    })
    .unwrap();
}

#[test]
fn an_aircraft_heads_straight_for_a_place_in_range_of_its_victim() {
    use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::CommandSource;
    use oxide_hour_logic::player::Relationship;
    use oxide_hour_logic::terrain::Terrain;
    use oxide_hour_logic::{partition, pathfind};
    use oxide_hour_map::height_map::WorldHeightMap;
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
    let gunship = data.things.find_index(b"Gunship").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let flier = new_object(&mut list, &mut ctx, gunship, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = oxide_hour_logic::object::set_position;
    set_position(&mut list, &ctx, flier, [55.0, 205.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [305.0, 205.0, 0.0]).unwrap();
    // It lifts off first.
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[2] > 1.0);
    let module = list.objects[flier]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        flier,
        module,
        enemy,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let mut path = None;
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if let Some(p) = &last_ai(&list.objects[flier]).path {
            path = Some(p.clone());
            break;
        }
    }
    // Two nodes, straight from where it is (at the goal's height) to a
    // free cell in the rifle's range of the victim, short of it.
    let path = path.expect("a path");
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    assert_eq!(path.nodes[first].next, Some(last));
    assert_eq!(path.nodes[first].next_optimized, Some(last));
    let goal = path.nodes[last].position;
    let enemy_at = list.objects[enemy].position;
    let (dx, dy) = (goal[0] - enemy_at[0], goal[1] - enemy_at[1]);
    let dist = (dx * dx + dy * dy).sqrt();
    assert!(goal[0] < enemy_at[0], "{goal:?}");
    assert!(dist > 50.0 && dist < 100.0, "{goal:?} at {dist}");
    // It flies there.
    let start = list.objects[flier].position[0];
    for _ in 0..30 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[0] > start + 10.0);
}

#[test]
fn an_aircraft_too_close_for_its_weapon_goes_on_past_its_victim() {
    use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::CommandSource;
    use oxide_hour_logic::player::Relationship;
    use oxide_hour_logic::terrain::Terrain;
    use oxide_hour_logic::{partition, pathfind};
    use oxide_hour_map::height_map::WorldHeightMap;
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
    let gunship = data.things.find_index(b"LongGunship").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let flier = new_object(&mut list, &mut ctx, gunship, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = oxide_hour_logic::object::set_position;
    set_position(&mut list, &ctx, flier, [55.0, 205.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [75.0, 205.0, 0.0]).unwrap();
    // It lifts off first.
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[2] > 1.0);
    let module = list.objects[flier]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        flier,
        module,
        enemy,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let mut path = None;
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if let Some(p) = &last_ai(&list.objects[flier]).path {
            path = Some(p.clone());
            break;
        }
    }
    // Inside the weapon's minimum range, ahead of it: it goes on past the
    // victim, halfway between the ranges (and the bounding circles) out,
    // the way it faces.
    let path = path.expect("a path");
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    assert_eq!(path.nodes[first].next_optimized, Some(last));
    let goal = path.nodes[last].position;
    let enemy_at = list.objects[enemy].position;
    // 67.5 between the ranges (both a quarter cell short, as
    // `getAttackRange` and `getMinimumAttackRange` rationalize them), 5
    // for its own circle, and the victim's.
    let out = goal[0] - enemy_at[0];
    assert!((72.5..78.75).contains(&out), "{goal:?}");
    assert_eq!(goal[1], enemy_at[1]);
}
