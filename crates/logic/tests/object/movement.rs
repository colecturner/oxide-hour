//! Where objects are and how they move: partition cells and looking,
//! collision geometry, the pathfinder, claiming cells, moving out of the way,
//! bridges, group columns, hover and deploy-style movement, and physics on
//! the ground.

use super::*;

#[test]
fn a_discrete_circle_keeps_the_last_edge_of_each_row() {
    use iron_dunes_logic::partition::DiscreteCircle;
    let circle = DiscreteCircle::new(0, 0, 2);
    assert_eq!(circle.edges, [(-1, 1, 2), (-2, 2, 1), (-2, 2, 0)]);
    let mut rows = Vec::new();
    circle.draw(|x1, x2, y| rows.push((x1, x2, y)));
    assert_eq!(
        rows,
        [(-1, 1, 2), (-1, 1, -2), (-2, 2, 1), (-2, 2, -1), (-2, 2, 0)]
    );
}

#[test]
fn the_partition_covers_cells_and_its_objects_look_from_them() {
    use iron_dunes_logic::partition::{self, CellShroudStatus};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let tank = data.things.find_index(b"Tank").unwrap();
    data.things.templates[tank].threat_value = 100;
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    // 200 units at 40 a cell is 5 cells, which the original's ceiling
    // makes 6.
    list.partition.init(&data.global_data, Some(&terrain));
    assert_eq!(list.partition.cell_count, [6, 6]);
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
        terrain: None,
        art: None,
    };
    let made = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[made].position = [100.0, 100.0, 0.0];
    assert_eq!(list.partition.dirty, [made]);
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(list.partition.dirty.is_empty());

    // The small sphere covers only the cell it is in, of the 4 it may.
    let cell = list.partition.cell_at(2, 2).unwrap();
    let data = list.partition.data[made].as_ref().unwrap();
    assert_eq!(
        (data.cells.as_slice(), data.coi_array_count),
        ([cell].as_slice(), 4)
    );
    assert_eq!(list.partition.cells[cell].cois, [made]);

    // It looks 150 units, 4 cells, for its own player, and threatens
    // its player's cells falling off to nothing at 5 cells.
    let cells = &list.partition.cells;
    let at = |x, y| &cells[list.partition.cell_at(x, y).unwrap()];
    assert_eq!(at(2, 2).shroud_status(1), CellShroudStatus::Clear);
    assert_eq!(at(5, 5).shroud_status(1), CellShroudStatus::Clear);
    assert_eq!(at(2, 2).shroud_status(0), CellShroudStatus::Shrouded);
    assert_eq!((at(2, 2).threat[1], at(3, 2).threat[1]), (100, 80));
    assert_eq!(at(2, 2).threat[0], 0);
    let look = list.objects[made].sightings.look;
    assert_eq!((look.how_far, look.for_whom), (150.0, 0b10));

    // A second tank 10 away shares the cell but does not touch it.
    let other = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[other].position = [110.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(list.partition.dirty.is_empty());
    // One touching it collides, and with no AI, physics would push it
    // away, which is not ported.
    let third = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[third].position = [101.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();
    // With no AI, physics pushes the two apart by their overlap (1, as
    // far apart as their unit spheres' radius) over the distance (1, the
    // least it takes), over their unit mass, each recording the other;
    // the untouched one is not pushed.
    let pushed = |i: usize| {
        let o = &list.objects[i];
        let m = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Physics(_)))
            .unwrap();
        let ModuleState::Physics(p) = &o.modules[m].state else {
            unreachable!()
        };
        (p.accel, p.last_collidee, schedule(o, m).unwrap().0)
    };
    let id = |i: usize| list.objects[i].id;
    assert_eq!(pushed(made), ([-1.0, 0.0, 0.0], id(third), 1));
    assert_eq!(pushed(third), ([1.0, 0.0, 0.0], id(made), 1));
    assert_eq!(pushed(other).0, [0.0; 3]);
}

#[test]
fn collide_tests_follow_the_original_geometry() {
    use iron_dunes_data::thing::GeometryInfo;
    use iron_dunes_logic::collide::{collide_test, CollideInfo, CollideLocAndNormal};
    let info = |position: [f32; 3], geometry_type, major, minor, angle| CollideInfo {
        position,
        geom: GeometryInfo {
            geometry_type,
            is_small: false,
            height: 10.0,
            major_radius: major,
            minor_radius: minor,
        },
        angle,
    };
    let mut cinfo = CollideLocAndNormal::default();
    // Spheres touch at the sum of their radii; the location is on the
    // first's surface toward the second.
    let a = info([0.0, 0.0, 0.0], 0, 2.0, 2.0, 0.0);
    let b = info([3.0, 0.0, 0.0], 0, 1.0, 1.0, 0.0);
    assert!(collide_test(&a, &b, &mut cinfo));
    assert_eq!(
        (cinfo.loc, cinfo.normal),
        ([2.0, 0.0, 0.0], [1.0, 0.0, 0.0])
    );
    let far = info([3.1, 0.0, 0.0], 0, 1.0, 1.0, 0.0);
    assert!(!collide_test(&a, &far, &mut CollideLocAndNormal::default()));
    // Boxes collide when a corner of one is in the other: a box turned
    // a quarter turn reaches 4 along x, not 8.
    let long = info([0.0, 0.0, 0.0], 2, 8.0, 1.0, 0.0);
    let turned = info([12.0, 0.0, 0.0], 2, 8.0, 1.0, std::f32::consts::FRAC_PI_2);
    assert!(!collide_test(
        &long,
        &turned,
        &mut CollideLocAndNormal::default()
    ));
    let near = info([8.5, 0.0, 0.0], 2, 8.0, 1.0, std::f32::consts::FRAC_PI_2);
    assert!(collide_test(&long, &near, &mut cinfo));
    // Cylinders closer than the smallest radius collide outright, the
    // location halfway up the lower's top.
    let c = info([0.0, 0.0, 0.0], 1, 5.0, 5.0, 0.0);
    let d = info([1.0, 0.0, 4.0], 1, 5.0, 5.0, 0.0);
    assert!(collide_test(&c, &d, &mut cinfo));
    assert_eq!(cinfo.loc[2], (4.0 + 0.0 + 10.0) * 0.5);
}

#[test]
fn the_pathfinder_marks_structures_and_picks_the_current_locomotor() {
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::pathfind::{self, CellType};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
    let soldier = data.things.find_index(b"Soldier").unwrap();
    let structure = data.things.find_index(b"Minelayer").unwrap();
    let current = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some((ai.current_locomotor, ai.current_locomotor_known)),
                _ => None,
            })
            .unwrap()
    };
    // Before the map is classified, the current locomotor is unknown.
    let early = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    assert_eq!(current(&list, early), (None, false));

    // A structure made before newMap is marked by it: a 60 by 80 box
    // steps in half cells, 13 by 17 steps by the original's ceiling.
    let first = new_object(&mut list, &mut ctx, structure, player, 0).unwrap();
    list.objects[first].position = [100.0, 100.0, 0.0];
    pathfind::new_map(&mut list, &ctx);
    let pathfinder = &list.pathfinder;
    assert_eq!(pathfinder.extent_hi, [19, 19]);
    let kind = |x, y| pathfinder.cell(x, y).unwrap().kind;
    let obstacles: Vec<_> = (0..20)
        .flat_map(|x| (0..20).map(move |y| (x, y)))
        .filter(|&(x, y)| kind(x, y) == CellType::Obstacle)
        .collect();
    let expected: Vec<_> = (7..14).flat_map(|x| (6..15).map(move |y| (x, y))).collect();
    assert_eq!(obstacles, expected);
    assert_eq!(pathfinder.infos_in_use, 63);
    let info = pathfinder.cell(7, 6).unwrap().info.unwrap();
    assert_eq!(info.obstacle, list.objects[first].id);
    // Clear cells beside it, but not only diagonally, are pinched.
    let pinched = |x, y| pathfinder.cell(x, y).unwrap().pinched;
    assert!(pinched(6, 10) && pinched(6, 6) && !pinched(6, 5));
    assert_eq!(kind(6, 10), CellType::Clear);

    // The zones came before the footprint: a zone for each block of ten
    // by ten clear cells, all one hierarchically, and the 16 layers'.
    // The structure's cells lost theirs, and the zones are due again at
    // frame 2.
    let zones = &pathfinder.zones;
    let zone = |x, y| pathfinder.cell(x, y).unwrap().zone;
    assert_eq!(zones.unknown, None);
    assert_eq!(zones.max_zone, 1 + 4 + 16);
    assert_eq!(
        [zone(0, 0), zone(0, 19), zone(19, 0), zone(19, 19)],
        [1, 2, 3, 4]
    );
    assert_eq!(zones.hierarchical[1..5], [1; 4]);
    assert_eq!((zone(7, 6), zone(13, 14)), (0, 0));
    assert_eq!(zones.next_frame_to_calculate, 2);
    // Before then the pathfinder's update takes the logical extent (the
    // 20 by 20 boundary's cells, less the last) and finds no paths, none
    // being queued.
    let mut later = list.clone();
    pathfind::process_pathfind_queue(&mut later, &mut ctx, 1).unwrap();
    assert_eq!(later.pathfinder.logical_extent, [[0, 0], [19, 19]]);
    later.pathfinder.logical_extent = [[0, 0]; 2];
    assert_eq!(later.pathfinder, list.pathfinder);
    pathfind::process_pathfind_queue(&mut later, &mut ctx, 2).unwrap();
    let pathfinder = &later.pathfinder;
    let (zones, zone) = (&pathfinder.zones, |x, y| {
        pathfinder.cell(x, y).unwrap().zone
    });
    assert_eq!(zones.next_frame_to_calculate, u32::MAX);
    // The structure's cells, in four blocks, are one zone apart from the
    // ground's, but one with it as terrain; a ground locomotor sees them
    // apart.
    let (obstacle, ground) = (zone(7, 6), zone(0, 0));
    let h = |z: u16| zones.hierarchical[z as usize];
    assert!(obstacle != 0 && h(obstacle) == h(zone(13, 14)) && h(obstacle) != h(ground));
    assert_eq!(
        zones.terrain[obstacle as usize],
        zones.terrain[ground as usize]
    );
    assert_ne!(
        zones.effective_zone(1, false, obstacle),
        zones.effective_zone(1, false, ground)
    );
    // Flying, all is zone 1.
    assert_eq!(zones.effective_zone(1 << 3, false, obstacle), 1);

    // On a clear cell the soldier walks; made inside an obstacle at the
    // origin it hovers, its first locomotor that flies.
    let walker = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    assert_eq!(current(&list, walker), (Some(0), true));
    let second = new_object(&mut list, &mut ctx, structure, player, 0).unwrap();
    pathfind::add_object_to_pathfind_map(&mut list, &ctx, second);
    assert_eq!(list.pathfinder.cell(0, 0).unwrap().kind, CellType::Obstacle);
    let hoverer = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    assert_eq!(current(&list, hoverer), (Some(1), true));
}

#[test]
fn an_idle_unit_claims_its_goal_and_moves_onto_it_on_frame_1() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::pathfind::{self, CellFlags};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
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
    // A 10 wide unit sits in the middle of one cell, which it claims.
    assert_eq!(
        pathfind::radius_and_center(&list.objects[made].geometry),
        (0, true)
    );
    let ai = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai.as_ref().clone()),
                _ => None,
            })
            .unwrap()
    };
    let offset = u32::from(ai(&list).machine.unwrap().idle_initial_sleep_offset);

    // Frame 0 updates nothing; on frame 1 the idle state puts the unit in
    // the middle of its cell.
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[made].position, [101.3, 57.8, 0.0]);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[made].position, [105.0, 55.0, 0.0]);
    // Moving there, to a new integer position, it stands on the cell too
    // (Object::setTriggerAreaFlagsForChangeInPosition's updatePos).
    let state = ai(&list);
    assert_eq!(state.pathfind_goal_cell, [10, 5]);
    assert_eq!(state.pathfind_cur_cell, [10, 5]);
    assert_eq!(list.objects[made].i_pos, [105, 55]);
    let cell = list.pathfinder.cell(10, 5).unwrap();
    assert_eq!(cell.goal_unit(), list.objects[made].id);
    assert_eq!(cell.info.unwrap().pos_unit, list.objects[made].id);
    assert_eq!(cell.flags, CellFlags::UnitPresentFixed);
    assert_eq!(list.pathfinder.infos_in_use, 1);
    // Its idle state sleeps two seconds and its offset; without physics
    // its locomotor wants calling every frame.
    assert_eq!(state.machine.unwrap().sleep_till, 1 + 60 + offset);
    assert_eq!(state.current_locomotor, Some(0));
    let module = list.objects[made]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    assert_eq!(module.update.unwrap().next_call_frame(), 2);

    // Moved within the integer position, nothing changes; moved a cell
    // over, it leaves its cell, still its goal, for the next.
    let id = list.objects[made].id;
    iron_dunes_logic::object::set_position(&mut list, &ctx, made, [105.4, 55.0, 0.0]).unwrap();
    assert_eq!(ai(&list).pathfind_cur_cell, [10, 5]);
    iron_dunes_logic::object::set_position(&mut list, &ctx, made, [115.0, 55.0, 0.0]).unwrap();
    assert_eq!(ai(&list).pathfind_cur_cell, [11, 5]);
    let old = list.pathfinder.cell(10, 5).unwrap();
    assert_eq!(old.flags, CellFlags::UnitGoal);
    assert_eq!(
        old.info.unwrap().pos_unit,
        iron_dunes_logic::object::INVALID_ID
    );
    let new = list.pathfinder.cell(11, 5).unwrap();
    assert_eq!(new.flags, CellFlags::UnitPresentMoving);
    assert_eq!(new.info.unwrap().pos_unit, id);
    assert_eq!(list.pathfinder.infos_in_use, 2);
    // Leaving the pathfinder's map, as a rider does, frees both.
    pathfind::remove_unit_from_pathfind_map(&mut list, &ctx, made).unwrap();
    assert_eq!(ai(&list).pathfind_cur_cell, [-1, -1]);
    assert_eq!(ai(&list).pathfind_goal_cell, [-1, -1]);
    assert_eq!(list.pathfinder.infos_in_use, 0);
}

#[test]
fn an_overlapping_unit_looks_for_the_nearest_cell_it_can_claim() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind::{self, destination};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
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
    // The first walker claims cell (10, 5) as its idle state starts.
    let first = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[first].position = [101.3, 57.8, 0.0];
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[first].position, [105.0, 55.0, 0.0]);

    // A second on top of it may not take its ally's goal: the spiral's
    // first step, a cell to the right, is free.
    let second = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[second].position = [105.0, 55.0, 0.0];
    let mut dest = list.objects[second].position;
    assert!(destination::adjust_to_possible_destination(&list, &ctx, second, &mut dest).unwrap());
    assert_eq!(dest, [115.0, 55.0, 0.0]);
    // Its own goal it may keep, and the destination stands.
    let mut dest = list.objects[first].position;
    assert!(destination::adjust_to_possible_destination(&list, &ctx, first, &mut dest).unwrap());
    assert_eq!(dest, [105.0, 55.0, 0.0]);
    // Off the map, it fails at once.
    let mut dest = [-30.0, 55.0, 0.0];
    assert!(!destination::adjust_to_possible_destination(&list, &ctx, second, &mut dest).unwrap());
    assert_eq!(dest, [-30.0, 55.0, 0.0]);
    // Cells off the map cannot be claimed.
    assert!(!destination::check_destination(&list, &ctx, second, [-1, 5], 0, 0, true).unwrap());
    assert!(destination::check_destination(&list, &ctx, second, [0, 5], 0, 0, true).unwrap());
}

#[test]
fn a_group_marches_in_columns_along_a_ground_path_around_a_ridge() {
    use iron_dunes_logic::ai::group::group_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::pathfind::search::find_ground_path;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.min_distance_for_group = 100.0;
    data.ai_data.distance_requires_group = 500.0;
    // A ridge of cliffs from the south edge up to y = 500, with open land to
    // its north, and a walled box in the north east.
    let flip_state_width = (81 + 7) / 8;
    let mut cell_cliff_state = vec![0u8; 81 * flip_state_width as usize];
    let mut cliff = |x: usize, y: usize| {
        cell_cliff_state[y * flip_state_width as usize + (x >> 3)] |= 1 << (x & 7);
    };
    for y in 0..50 {
        for x in 25..28 {
            cliff(x, y);
        }
    }
    for i in 55..76 {
        for (x, y) in [(i, 55), (i, 75), (55, i), (75, i)] {
            cliff(x, y);
        }
    }
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
        flip_state_width,
        cell_cliff_state,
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
    let from = [130.0, 100.0, 0.0];
    let goal = [500.0, 100.0, 0.0];
    // The shared path goes over the end of the ridge, a path's width clear.
    let path = find_ground_path(&mut list, &ctx, from, goal, 6, false)
        .unwrap()
        .unwrap();
    assert!(path.is_optimized);
    let mut node = path.first();
    let mut north = 0.0f32;
    while let Some(at) = node {
        north = north.max(path.nodes[at].position[1]);
        node = path.nodes[at].next_optimized;
    }
    assert!(north >= 500.0, "{north}");
    assert_eq!(path.nodes[path.first().unwrap()].position, from);
    // A goal with no way to it has no path, and the search can go again.
    let walled = [650.0, 650.0, 0.0];
    assert!(find_ground_path(&mut list, &ctx, from, walled, 6, false)
        .unwrap()
        .is_none());
    assert!(find_ground_path(&mut list, &ctx, from, goal, 6, false)
        .unwrap()
        .is_some());

    let rookie = data.things.find_index(b"Rookie").unwrap();
    let mut group = Vec::new();
    for i in 0..8 {
        let unit = new_object(&mut list, &mut ctx, rookie, team, 0).unwrap();
        let at = [100.0 + i as f32 * 10.0, 100.0, 0.0];
        iron_dunes_logic::object::set_position(&mut list, &ctx, unit, at).unwrap();
        group.push(unit);
    }
    partition::update(&mut list, &mut ctx).unwrap();
    group_move_to_position(&mut list, &mut ctx, &group, goal, CommandSource::Script).unwrap();
    let mut ends = Vec::new();
    for &unit in &group {
        let ai = last_ai(&list.objects[unit]);
        let machine = ai.machine.as_ref().unwrap();
        assert!(
            matches!(machine.state, AiStateId::FollowPath(_)),
            "{:?}",
            machine.state
        );
        assert!(machine.goal_path.len() > 1, "{:?}", machine.goal_path);
        // Each marches over the ridge's end.
        assert!(machine.goal_path.iter().any(|p| p[1] >= 480.0));
        let end = *machine.goal_path.last().unwrap();
        assert!(!ends.contains(&end), "{end:?} twice");
        ends.push(end);
    }
    // They spread over the columns at the goal, near it, on its side of the
    // ridge.
    for end in &ends {
        assert!(
            end[0] > 280.0 && (end[0] - goal[0]).abs() < 100.0,
            "{end:?}"
        );
        assert!((end[1] - goal[1]).abs() < 100.0, "{end:?}");
    }
    for _ in 0..30 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }

    // Two together keep to a move each: too few to march.
    let (a, b) = (group[0], group[1]);
    let pair = [a, b];
    group_move_to_position(&mut list, &mut ctx, &pair, goal, CommandSource::Script).unwrap();
    let machine = last_ai(&list.objects[a]).machine.as_ref().unwrap();
    assert!(
        !matches!(machine.state, AiStateId::FollowPath(_)),
        "{:?}",
        machine.state
    );
}

#[test]
fn a_deploy_style_unit_moves_while_it_is_ready_to_move() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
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
    let launcher = data.things.find_index(b"Launcher").unwrap();
    let unit = new_object(&mut list, &mut ctx, launcher, mine, 0).unwrap();
    let at = [100.0, 100.0, 0.0];
    iron_dunes_logic::object::set_position(&mut list, &ctx, unit, at).unwrap();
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
fn a_unit_moves_out_of_the_way_of_an_allys_path() {
    use iron_dunes_logic::ai::moving::{ai_move_away_from_unit, ai_move_to_position};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, CommandSource, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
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
    let mover = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    let ally = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[mover].position = [55.0, 205.0, 0.0];
    list.objects[ally].position = [205.0, 205.0, 0.0];
    let module = pathfind::ai_module(&list, mover).unwrap();
    let ai_of = |list: &ObjectList, at: usize| -> AiState {
        match &list.objects[at].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };

    // The mover's path runs along a row of cells, past the ally.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        mover,
        module,
        [355.0, 205.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    assert!(ai_of(&list, mover).path.is_some());
    let mover_id = list.objects[mover].id;

    // Without a path, the unit only notes who it moved from.
    let ally_id = list.objects[ally].id;
    ai_move_away_from_unit(&mut list, &mut ctx, mover, module, ally).unwrap();
    let state = ai_of(&list, mover);
    assert_eq!(state.move_out_of_way[0], ally_id);
    assert!(state.machine.unwrap().temporary.is_none());

    // The ally finds a way clear of the path, in the temporary state, for
    // at most ten seconds; the current state stays idle, so it is not
    // moving, as the original's isMoving has it.
    ai_move_away_from_unit(&mut list, &mut ctx, ally, module, mover).unwrap();
    let state = ai_of(&list, ally);
    let machine = state.machine.as_ref().unwrap();
    let temporary = machine.temporary.as_ref().expect("a temporary state");
    assert_eq!(temporary.frame_end, ctx.frame + 300);
    assert!(temporary.move_to.waiting_for_path);
    assert_eq!(state.move_out_of_way[0], mover_id);
    assert!(state.is_idle() && !state.is_moving());
    assert!(!state.waiting_for_path);
    let path = state.path.as_ref().expect("a path");
    let end = path.nodes[path.last().unwrap()].position;
    assert!((end[1] - 205.0).abs() >= 5.0, "still in the way at {end:?}");

    // Told again by the same unit, it goes on as it was.
    let before = state.path.clone();
    ai_move_away_from_unit(&mut list, &mut ctx, ally, module, mover).unwrap();
    assert_eq!(ai_of(&list, ally).path, before);

    // A walker without physics never gets there, so the state runs out of
    // time on the frame after its last: the path goes, and the units it
    // moved from are forgotten.
    let frame_end = temporary.frame_end;
    while ai_of(&list, ally).machine.unwrap().temporary.is_some() {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
        assert!(ctx.frame <= frame_end + 2, "still moving out of the way");
    }
    assert_eq!(ctx.frame, frame_end + 2);
    let state = ai_of(&list, ally);
    assert!(state.path.is_none());
    assert_eq!(state.move_out_of_way, [0, 0]);
    assert!(!state.can_path_through_units);
    assert!(state.movement_complete || !state.is_moving);
}

#[test]
fn a_path_climbs_onto_a_bridge_and_leaves_it_by_its_ends() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, CommandSource, ModuleState};
    use iron_dunes_logic::object::{set_position, LAYER_GROUND};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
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
    // A low, level deck, which blocks the ground under it, along y = 205.
    let bridge = Bridge::new(
        b"Deck".to_vec(),
        BridgeInfo {
            from: [200.0, 205.0, 1.0],
            to: [400.0, 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [200.0, 225.0, 1.0],
            from_right: [200.0, 185.0, 1.0],
            to_left: [400.0, 225.0, 1.0],
            to_right: [400.0, 185.0, 1.0],
        },
    );
    list.bridges.push(bridge);
    let deck = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = deck;
    assert_ne!(deck, LAYER_GROUND);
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
    assert_eq!(list.pathfinder.zones.unknown, None);
    let walker = data.things.find_index(b"Walker").unwrap();
    let mover = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    set_position(&mut list, &ctx, mover, [125.0, 205.0, 0.0]).unwrap();
    let module = pathfind::ai_module(&list, mover).unwrap();
    let ai = |list: &ObjectList, at: usize| -> AiState {
        match &list.objects[at].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };
    let layers = |state: &AiState| -> Vec<u8> {
        let path = state.path.as_ref().expect("a path");
        let mut layers = Vec::new();
        let mut node = path.first();
        while let Some(n) = node {
            layers.push(path.nodes[n].layer);
            node = path.nodes[n].next;
        }
        layers
    };

    // Up onto the deck from the ground: it starts on the ground and ends
    // on the deck, at the deck's height.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        mover,
        module,
        [305.0, 205.0, 1.0],
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list, mover);
    let on_path = layers(&state);
    assert_eq!(on_path.first(), Some(&LAYER_GROUND));
    assert_eq!(on_path.last(), Some(&deck));
    let path = state.path.as_ref().unwrap();
    assert_eq!(path.nodes[path.last().unwrap()].position[2], 1.0);

    // Off the deck past its far end: it starts on the deck, and ends on
    // the ground. The hierarchical search starts from the bridge's ends.
    let leaver = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    set_position(&mut list, &ctx, leaver, [315.0, 205.0, 1.0]).unwrap();
    iron_dunes_logic::object::set_layer(&mut list, &ctx, leaver, deck).unwrap();
    ai_move_to_position(
        &mut list,
        &mut ctx,
        leaver,
        module,
        [505.0, 205.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list, leaver);
    let on_path = layers(&state);
    assert_eq!(on_path.first(), Some(&deck));
    assert_eq!(on_path.last(), Some(&LAYER_GROUND));
    let path = state.path.as_ref().unwrap();
    assert_eq!(path.nodes[path.last().unwrap()].position[2], 0.0);
}

#[test]
fn a_move_waits_for_the_path_the_pathfinder_finds() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, LocomotorGoalType, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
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

    // Told by the AI to move, the idle unit enters the move-to state. A
    // human player's unit may not end a move outside the logical extent,
    // which is only the first cell before the pathfinder's first update:
    // the spiral around the destination reaches it, so the destination
    // moves there, and the unit claims it. The path is queued.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        made,
        module,
        [73.0, 42.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    let state = ai(&list);
    let machine = state.machine.clone().unwrap();
    assert_eq!(machine.goal_position, [73.0, 42.0, 0.0]);
    let AiStateId::MoveTo(move_to) = machine.state else {
        panic!("not moving");
    };
    assert_eq!(move_to.goal_position, [5.0, 5.0, 0.0]);
    assert!(move_to.waiting_for_path && move_to.adjusts_destination);
    assert!(state.is_moving() && state.waiting_for_path && state.is_final_goal);
    assert_eq!(state.requested_destination, [5.0, 5.0, 0.0]);
    assert_eq!(state.pathfind_goal_cell, [0, 0]);
    assert_eq!(list.pathfinder.queue, [list.objects[made].id]);

    // Its update waits for the path, noting the frame.
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");

    // The pathfinder's update, with the logical extent now the map's,
    // finds the path: the cells on the straight line to the goal are
    // tried first, at half a step's cost each, so the path follows that
    // line's cells, back from the goal to the unit's feet; the unit
    // walks straight from its feet to the goal. It stops waiting, and
    // its locomotor heads along the path.
    assert_eq!(list.pathfinder.logical_extent, [[0, 0], [19, 19]]);
    assert!(list.pathfinder.queue.is_empty());
    let state = ai(&list);
    assert!(!state.waiting_for_path);
    assert_eq!(state.locomotor_goal, LocomotorGoalType::PositionOnPath);
    let path = state.path.clone().unwrap();
    let mut nodes = Vec::new();
    let mut node = path.first();
    while let Some(n) = node {
        nodes.push(path.nodes[n].position);
        node = path.nodes[n].next;
    }
    let cells = [
        (10, 4),
        (9, 4),
        (8, 4),
        (8, 3),
        (7, 3),
        (6, 3),
        (6, 2),
        (5, 2),
        (4, 2),
        (4, 1),
        (3, 1),
        (2, 1),
        (2, 0),
        (1, 0),
        (0, 0),
    ];
    let mut expected = vec![[101.3, 57.8, 0.0]];
    expected.extend(cells.map(|(x, y)| [x as f32 * 10.0 + 5.0, y as f32 * 10.0 + 5.0, 0.0]));
    assert_eq!(nodes, expected);
    let first = path.first().unwrap();
    assert_eq!(path.nodes[first].next_optimized, path.last());
    assert!(path.is_optimized && !path.blocked_by_ally);
    // The search gave back the cells on its lists, keeping only the
    // goal's.
    assert_eq!(list.pathfinder.cumulative_cells_allocated, 22);
    assert_eq!(list.pathfinder.infos_in_use, 1);

    // The move state takes the path, and measures how far the unit has
    // left along it: from its feet, the path's end is in a clear line,
    // so the unit heads straight there. The locomotor then heads for the
    // same point, which comes back from the path's cache, and moves
    // toward it; without physics, the unit stays where it is.
    ctx.frame = 1;
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");
    assert_eq!(list.objects[made].position, [101.3, 57.8, 0.0]);
    let state = ai(&list);
    let AiStateId::MoveTo(move_to) = state.machine.clone().unwrap().state else {
        panic!("not moving");
    };
    assert!(!move_to.waiting_for_path && !move_to.try_one_more_repath);
    assert_eq!(move_to.path_timestamp, 1);
    assert_eq!(move_to.path_goal_position, [5.0, 5.0, 0.0]);
    assert_eq!(state.pathfind_goal_cell, [0, 0]);
    let path = state.path.unwrap();
    let (dx, dy) = (5.0f32 - 101.3, 5.0f32 - 57.8);
    assert!(path.cpop_valid);
    assert_eq!(path.cpop_in, [101.3, 57.8, 0.0]);
    assert_eq!(path.cpop_out.pos_on_path, [5.0, 5.0, 0.0]);
    assert_eq!(path.cpop_out.dist_along_path, (dx * dx + dy * dy).sqrt());
    assert_eq!(path.cpop_countdown, 19);
}

#[test]
fn physics_rests_objects_on_the_ground_and_lets_others_fall() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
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
    let tank = data.things.find_index(b"Barrel").unwrap();
    let resting = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[resting].position = [50.0, 50.0, 0.0];
    list.objects[resting].orientation = 0.7;
    // The transform is the angle's, as `setOrientation` builds it.
    list.objects[resting].rotation = None;
    let falling = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[falling].position = [150.0, 150.0, 5.0];
    let physics = |list: &ObjectList, object: usize| {
        let module = list.objects[object]
            .modules
            .iter()
            .find(|m| matches!(m.state, ModuleState::Physics(_)))
            .unwrap();
        let ModuleState::Physics(p) = &module.state else {
            unreachable!()
        };
        (p.as_ref().clone(), module.update.unwrap().next_call_frame())
    };
    // First called on frame 1.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();

    // Gravity's pull is taken back by the ground; at rest, the module
    // sleeps forever. The transform set again gives the orientation as
    // its rotation's atan2.
    let (p, next) = physics(&list, resting);
    assert_eq!((p.vel, p.accel, p.prev_accel[2]), ([0.0; 3], [0.0; 3], 0.0));
    assert_eq!(next, UPDATE_SLEEP_FOREVER);
    let angle = (f64::from(0.7f32.sin()).atan2(f64::from(0.7f32.cos()))) as f32;
    assert_eq!(list.objects[resting].orientation, angle);
    assert_eq!(list.objects[resting].position, [50.0, 50.0, 0.0]);

    // One above the ground falls a unit a frame, faster each frame.
    let (p, next) = physics(&list, falling);
    assert_eq!(
        (p.vel, list.objects[falling].position[2]),
        ([0.0, 0.0, -1.0], 4.0)
    );
    assert_eq!(next, 2);
    update_objects(&mut list, &mut ctx).unwrap();
    let (p, _) = physics(&list, falling);
    assert_eq!((p.vel[2], list.objects[falling].position[2]), (-2.0, 2.0));
    // It lands next frame, too slowly to be hurt, the ground taking back
    // the speed it had left to fall.
    let health = iron_dunes_logic::body::health(&list.objects[falling]);
    update_objects(&mut list, &mut ctx).unwrap();
    let (p, _) = physics(&list, falling);
    assert_eq!((p.vel[2], list.objects[falling].position[2]), (-2.0, 0.0));
    assert_eq!(
        iron_dunes_logic::body::health(&list.objects[falling]),
        health
    );
    update_objects(&mut list, &mut ctx).unwrap();
    let (p, next) = physics(&list, falling);
    assert_eq!((p.vel[2], list.objects[falling].position[2]), (0.0, 0.0));
    assert_eq!(next, UPDATE_SLEEP_FOREVER);
}

#[test]
fn a_hover_unit_lifts_toward_its_preferred_height() {
    // Its lift is 4 a frame squared against gravity's 1, its mass 2.
    run_frames(b"Hoverer", 30, |list, made, frame| {
        let o = &list.objects[made];
        let (p, next) = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Physics(p) => {
                    Some((p.as_ref().clone(), m.update.unwrap().next_call_frame()))
                }
                _ => None,
            })
            .unwrap();
        // The AI updates before physics, so physics, due on frame 1, takes
        // the lift that frame; it then stays awake while the object moves.
        let expected = match frame {
            // Made, then frame 0 runs nothing.
            0 | 1 => (0.0, 0.0, 0, 1),
            // Frame 1: the whole lift, less gravity; motive 10 frames.
            2 => (3.0000005, 3.0000005, 11, 2),
            // Frame 2: stopping in time needs only gravity: no lift.
            3 => (5.000001, 2.0000005, 11, 3),
            // Frame 3: the whole lift again, motive from now.
            4 => (10.000002, 5.000001, 13, 4),
            // Coasting up past the height of 10, then falling back to it.
            9 => (20.000004, 0.0, 13, 9),
            14 => (9.000004, -0.9999995, 23, 14),
            _ => return,
        };
        assert_eq!(
            (o.position[2], p.vel[2], p.motive_force_expires, next),
            expected,
            "frame {frame}"
        );
        assert_eq!(p.accel, [0.0; 3]);
    })
    .unwrap();
}

#[test]
fn a_unit_in_a_footprint_takes_the_closest_path_out() {
    use iron_dunes_logic::ai::moving::ai_follow_path;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let structure = data.things.find_index(b"Minelayer").unwrap();
    let terrorist = data.things.find_index(b"Terrorist").unwrap();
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
    // Placed with the map, a structure's footprint is an obstacle whose
    // cells are in no zone until the zones are calculated again, on
    // frame 2; a unit standing in it is told to leave, ignoring it.
    let made = new_object(&mut list, &mut ctx, structure, player, 0).unwrap();
    set_position(&mut list, &ctx, made, [100.0, 100.0, 0.0]).unwrap();
    let unit = new_object(&mut list, &mut ctx, terrorist, player, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 100.0, 0.0]).unwrap();
    pathfind::new_map(&mut list, &ctx);
    let obstacle = list.objects[made].id;
    let module = list.objects[unit]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let to = [150.0, 150.0, 0.0];
    ai_follow_path(
        &mut list,
        &mut ctx,
        unit,
        module,
        vec![to],
        obstacle,
        CommandSource::Ai,
        false,
    )
    .unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let ai = last_ai(&list.objects[unit]);
    // No path joins the footprint's zone to the destination's, so the
    // closest path is taken, and is to be tried again.
    assert!(ai.retry_path);
    let path = ai.path.as_ref().unwrap();
    // It reaches the destination's cell, which stays requested.
    assert_eq!(ai.requested_destination, [155.0, 155.0, 0.0]);
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    assert_eq!(path.nodes[first].position, [100.0, 100.0, 0.0]);
    assert_eq!(path.nodes[last].position, [155.0, 155.0, 0.0]);
    assert_eq!(list.pathfinder.ignore_obstacle, 0);
}

#[test]
fn a_unit_told_to_move_while_out_of_the_way_finishes_that_first() {
    use iron_dunes_logic::ai::moving::{ai_move_away_from_unit, ai_move_to_position};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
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
    let mover = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    let ally = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[mover].position = [55.0, 205.0, 0.0];
    list.objects[ally].position = [205.0, 205.0, 0.0];
    let module = pathfind::ai_module(&list, mover).unwrap();
    let ai_of = |list: &ObjectList, at: usize| -> AiState {
        match &list.objects[at].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };

    // The mover's path runs along a row of cells, past the ally.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        mover,
        module,
        [355.0, 205.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    assert!(ai_of(&list, mover).path.is_some());
    let mover_id = list.objects[mover].id;

    // Without a path, the unit only notes who it moved from.
    let ally_id = list.objects[ally].id;
    ai_move_away_from_unit(&mut list, &mut ctx, mover, module, ally).unwrap();
    let state = ai_of(&list, mover);
    assert_eq!(state.move_out_of_way[0], ally_id);
    assert!(state.machine.unwrap().temporary.is_none());

    // The ally moves out of the way, in the temporary state.
    ai_move_away_from_unit(&mut list, &mut ctx, ally, module, mover).unwrap();
    let state = ai_of(&list, ally);
    let machine = state.machine.as_ref().unwrap();
    let temporary = machine.temporary.as_ref().expect("a temporary state");
    assert_eq!(temporary.frame_end, ctx.frame + 300);
    assert!(temporary.move_to.waiting_for_path);
    assert_eq!(state.move_out_of_way[0], mover_id);
    assert!(state.is_idle() && !state.is_moving());
    assert!(!state.waiting_for_path);
    let path = state.path.as_ref().expect("a path");
    let end = path.nodes[path.last().unwrap()].position;
    let frame_end = temporary.frame_end;

    // Told to move, its machine clears, but the move out of the way stays,
    // as in the original, and updates in place of the new move until it
    // runs out of time.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        ally,
        module,
        [205.0, 355.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    let state = ai_of(&list, ally);
    let machine = state.machine.as_ref().unwrap();
    let temporary = machine.temporary.as_ref().expect("a temporary state");
    assert_eq!(temporary.frame_end, frame_end);
    assert_eq!(temporary.move_to.goal_position, end);
    let AiStateId::MoveTo(move_to) = &machine.state else {
        panic!("not moving: {:?}", machine.state);
    };
    assert_eq!(move_to.goal_position, [205.0, 355.0, 0.0]);
    while ai_of(&list, ally).machine.unwrap().temporary.is_some() {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
        assert!(ctx.frame <= frame_end + 2, "still moving out of the way");
    }
    // Its path goes as the move out of the way ends; the new move, with
    // none and no longer waiting for one, fails as the original's does,
    // and the unit idles.
    let state = ai_of(&list, ally);
    assert!(state.path.is_none());
    assert_eq!(state.machine.unwrap().state, AiStateId::Idle);
}
