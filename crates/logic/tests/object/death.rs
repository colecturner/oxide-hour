//! Die and slow-death modules: object creation lists, crates, riders of dead
//! transports, spiralling helicopters, holes and hulks left behind.

use super::*;

#[test]
fn a_create_object_die_makes_its_list() {
    let count = std::cell::Cell::new(0);
    let dead = std::cell::Cell::new(None);
    run_frames(b"Phoenix", 4, |list, made, _| {
        if dead.get().is_none() {
            dead.set(Some(list.objects[made].id));
        }
        count.set(
            list.objects
                .iter()
                .filter(|o| Some(o.producer) == dead.get())
                .count(),
        );
    })
    .unwrap();
    assert_eq!(count.get(), 3);
}

#[test]
fn a_create_crate_die_makes_the_crates_it_qualifies_for() {
    let count = std::cell::Cell::new(0);
    let dead = std::cell::Cell::new(None);
    run_frames(b"Pinata", 4, |list, made, _| {
        if dead.get().is_none() {
            dead.set(Some(list.objects[made].id));
        }
        count.set(
            list.objects
                .iter()
                .filter(|o| Some(o.id) != dead.get())
                .count(),
        );
    })
    .unwrap();
    // Only the first: the dead is no hero and has no killer.
    assert_eq!(count.get(), 1);
}

#[test]
fn an_instant_death_runs_its_object_creation_list() {
    let made_objects = std::cell::RefCell::new(Vec::new());
    let fuse = std::cell::Cell::new(None);
    run_frames(b"Fuse", 4, |list, made, _| {
        if fuse.get().is_none() {
            fuse.set(Some(list.objects[made].id));
        }
        let fuse = fuse.get().unwrap();
        *made_objects.borrow_mut() = list
            .objects
            .iter()
            .filter(|o| o.producer == fuse)
            .map(|o| {
                let physics = o.modules.iter().find_map(|m| match &m.state {
                    ModuleState::Physics(p) => Some(p.flags & ALLOW_BOUNCE != 0),
                    _ => None,
                });
                (o.position[0], physics.unwrap())
            })
            .collect();
    })
    .unwrap();
    // Two where the fuse stands, offset, then one sent flying: it bounces.
    let made_objects = made_objects.into_inner();
    assert_eq!(made_objects.len(), 3);
    assert_eq!(made_objects[0], (5.0, false));
    assert_eq!(made_objects[1], (5.0, false));
    assert!(made_objects[2].1);
}

#[test]
fn a_dying_helicopter_spirals_down_and_leaves_its_rubble() {
    use iron_dunes_logic::frame::update_objects;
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
    let copter = data.things.find_index(b"CrashingCopter").unwrap();
    let rubble = data.things.find_index(b"CopterRubble").unwrap();
    let flier = new_object(&mut list, &mut ctx, copter, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, flier, [205.0, 205.0, 0.0]).unwrap();
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[2] > 1.0);
    let info = iron_dunes_logic::body::DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    iron_dunes_logic::body::attempt_damage(&mut list, &mut ctx, flier, &info).unwrap();
    assert!(list.objects[flier].effectively_dead);
    let start = list.objects[flier].orientation;
    let held = 1 << iron_dunes_data::module::DISABLED_HELD;
    let mut landed = None;
    for frame in 0..300 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if !list.is_live(flier) {
            break;
        }
        if landed.is_none() && list.objects[flier].disabled_mask & held != 0 {
            landed = Some(frame);
        }
    }
    // It spun and drifted on its way down, was held on landing, and a few
    // frames later was destroyed, its rubble left behind.
    let landed = landed.expect("it landed");
    assert!(landed > 0, "{landed}");
    assert!(!list.is_live(flier));
    let rubble = list
        .objects
        .iter()
        .position(|o| o.template == rubble)
        .expect("rubble");
    assert_ne!(list.objects[rubble].orientation, start);
    let [x, y, _] = list.objects[rubble].position;
    assert!((x - 205.0).abs() + (y - 205.0).abs() > 1.0, "{x} {y}");
}

#[test]
fn a_dying_building_leaves_a_hole_that_heals_while_it_waits() {
    use iron_dunes_logic::body::{attempt_damage, health, max_health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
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
    let shack = data.things.find_index(b"RebuildableShack").unwrap();
    let hole = data.things.find_index(b"ShackHole").unwrap();
    let shack = new_object(&mut list, &mut ctx, shack, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, shack, [105.0, 105.0, 0.0]).unwrap();
    iron_dunes_logic::object::set_orientation(&mut list, &ctx, shack, 1.0).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let blow = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, shack, &blow).unwrap();
    // The hole stands where it stood, as big, its health as made but its
    // greatest the data's.
    let hole = list
        .objects
        .iter()
        .position(|o| o.template == hole)
        .expect("a hole");
    let h = &list.objects[hole];
    assert_eq!(h.position[..2], [105.0, 105.0]);
    assert_eq!(h.orientation, 1.0);
    assert_eq!(h.geometry.major_radius, 15.0);
    assert_eq!(h.geometry.minor_radius, 12.0);
    assert_eq!(max_health(h), 50.0);
    assert_eq!(health(h), 10.0);
    // It heals 30% of its greatest health a second while it waits a
    // second for its worker.
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(
        (health(&list.objects[hole]) - 15.0).abs() < 0.01,
        "{}",
        health(&list.objects[hole])
    );
}

#[test]
fn a_battle_bus_lives_again_as_a_hulk_until_left_empty() {
    use iron_dunes_logic::body::{attempt_damage, health, max_health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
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
    let bus = data.things.find_index(b"UndeadBus").unwrap();
    let rider = data.things.find_index(b"BusRider").unwrap();
    let bus = new_object(&mut list, &mut ctx, bus, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, bus, [105.0, 105.0, 0.0]).unwrap();
    for _ in 0..3 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let rider = list
        .objects
        .iter()
        .position(|o| o.template == rider)
        .expect("a rider");
    let blow = |amount| DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount,
        kill: false,
        status_type: 0,
    };
    // A killing blow leaves it alive on its second life, its rider hurt.
    attempt_damage(&mut list, &mut ctx, bus, &blow(1000.0)).unwrap();
    let b = &list.objects[bus];
    assert!(!b.effectively_dead);
    assert_eq!(max_health(b), 50.0);
    assert_eq!(health(b), 50.0);
    assert_eq!(health(&list.objects[rider]), 50.0);
    // It is thrown up, then lands held.
    let held = 1 << iron_dunes_data::module::DISABLED_HELD;
    let mut highest: f32 = 0.0;
    for _ in 0..60 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        highest = highest.max(list.objects[bus].position[2]);
    }
    assert!(highest > 1.0, "{highest}");
    assert_ne!(list.objects[bus].disabled_mask & held, 0);
    assert!(!list.objects[bus].effectively_dead);
    // Left empty, it dies a while later.
    attempt_damage(&mut list, &mut ctx, rider, &blow(1000.0)).unwrap();
    let mut died = None;
    for frame in 0..120 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[bus].effectively_dead {
            died = Some(frame);
            break;
        }
    }
    let died = died.expect("it died");
    assert!(died >= 30, "{died}");
}
