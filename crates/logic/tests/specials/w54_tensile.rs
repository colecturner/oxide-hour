// Regression tests for `TensileFormationUpdate`, ported from EA's
// TensileFormationUpdate.cpp; see reference/ea-TensileFormationUpdate.cpp.
use iron_dunes_core::random::Random;
use iron_dunes_data::module::MODEL_CONDITION_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals, BODY_DAMAGED, BODY_RUBBLE};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::pathfind::CellType;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::tensile::{TensileFormation, TensileLink};
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::topple::{Topple, ToppleState};
use iron_dunes_logic::update::{UpdateRef, UPDATE_SLEEP_FOREVER};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object AvalancheChunk
  KindOf = IGNORED_IN_GUI
  VisionRange = 0
  Geometry = CYLINDER
  GeometryMajorRadius = 30
  GeometryMinorRadius = 30
  GeometryHeight = 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TensileFormationUpdate ModuleTag_06
    Enabled = No
    CrackSound = AvalancheCrack
  End
End
Object Shrub
  KindOf = SHRUBBERY
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 4
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ToppleUpdate ModuleTag_Topple
    InitialVelocityPercent = 50%
    InitialAccelPercent = 20%
    KillWhenStartToppling = No
    KillWhenFinishedToppling = No
  End
End
";

fn flat_height_map() -> WorldHeightMap {
    WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    with_height_map(flat_height_map(), f);
}

fn with_height_map<F>(height_map: WorldHeightMap, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    data.global_data.partition_cell_size = 40.0;
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn tensile_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::TensileFormation(_)))
        .expect("a TensileFormationUpdate")
}

fn tensile(list: &ObjectList, object: usize) -> &TensileFormation {
    let module = tensile_module(list, object);
    let ModuleState::TensileFormation(t) = &list.objects[object].modules[module].state else {
        unreachable!("a TensileFormationUpdate");
    };
    t
}

fn tensile_mut(list: &mut ObjectList, object: usize) -> &mut TensileFormation {
    let module = tensile_module(list, object);
    let ModuleState::TensileFormation(t) = &mut list.objects[object].modules[module].state else {
        unreachable!("a TensileFormationUpdate");
    };
    t
}

fn set_wake(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, frames: u32) {
    let module = tensile_module(list, object);
    let phase = list.objects[object].modules[module]
        .update_phase(&ctx.things.templates[list.objects[object].template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        ctx.frame,
        frames,
        phase,
    );
}

fn next_call_frame(list: &ObjectList, object: usize) -> u32 {
    let module = tensile_module(list, object);
    list.objects[object].modules[module]
        .update
        .expect("an update module")
        .next_call_frame()
}

fn damage_state(list: &ObjectList, object: usize) -> u8 {
    let body = list.objects[object].body.expect("a body");
    match &list.objects[object].modules[body].state {
        ModuleState::ActiveBody(body) => body.damage_state,
        _ => unreachable!("an active body"),
    }
}

fn set_body_damaged(list: &mut ObjectList, object: usize) {
    let body = list.objects[object].body.expect("a body");
    let ModuleState::ActiveBody(body) = &mut list.objects[object].modules[body].state else {
        unreachable!("an active body");
    };
    body.current_health = 49.0;
    body.damage_state = BODY_DAMAGED;
}

fn condition_bit(name: &str) -> u128 {
    let index = MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
}

fn topple(list: &ObjectList, object: usize) -> &Topple {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Topple(_)))
        .expect("a ToppleUpdate");
    let ModuleState::Topple(t) = &list.objects[object].modules[module].state else {
        unreachable!("a ToppleUpdate");
    };
    t
}

/// The object was made at frame 0; its modules' first update is the
/// next frame, as `register_object` schedules it.
fn first_update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
    assert_eq!(ctx.frame, 1);
    update_objects(list, ctx).unwrap();
}

fn chunk_pair(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> (usize, usize) {
    let first = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
    let second = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
    list.objects[first].position = [0.0, 0.0, 0.0];
    list.objects[second].position = [10.0, 0.0, 0.0];
    partition::update(list, ctx).unwrap();
    (first, second)
}

#[test]
fn the_first_disabled_update_initializes_links_and_sleeps_thirty() {
    with_game(|list, ctx| {
        let (first, second) = chunk_pair(list, ctx);
        // The constructor: disabled, no links, no inertia and the slide
        // elevation at 255, waking on the first frame.
        {
            let t = tensile(list, first);
            assert!(!t.enabled);
            assert!(!t.links_inited);
            assert_eq!(t.inertia, [0.0; 3]);
            assert_eq!(t.life, 0);
            assert_eq!(t.lowest_slide_elevation, 255.0);
            assert!(t.links.iter().all(|l| l.id == INVALID_ID));
        }
        assert_eq!(next_call_frame(list, first), 1);
        let (first_id, second_id) = (list.objects[first].id, list.objects[second].id);

        first_update(list, ctx);

        let (a, b) = (tensile(list, first), tensile(list, second));
        assert!(a.links_inited && b.links_inited);
        assert_eq!(a.links[0].id, second_id);
        assert_eq!(a.links[0].tensor, [10.0, 0.0, 0.0]);
        assert_eq!(b.links[0].id, first_id);
        assert_eq!(b.links[0].tensor, [-10.0, 0.0, 0.0]);
        assert_eq!(a.life, 0);
        assert_eq!(b.life, 0);
        assert_eq!(next_call_frame(list, first), 31);
        assert_eq!(next_call_frame(list, second), 31);
        for object in [first, second] {
            let angle = list.objects[object].orientation;
            assert!((-std::f32::consts::PI..=std::f32::consts::PI).contains(&angle));
        }
    });
}

#[test]
fn the_tensor_blend_is_ninety_three_seven() {
    with_game(|list, ctx| {
        let (first, second) = chunk_pair(list, ctx);
        first_update(list, ctx);
        // A frame for the first chunk: the linked chunk has moved.
        list.objects[second].position = [20.0, 0.0, 0.0];
        tensile_mut(list, first).enabled = true;
        set_wake(list, ctx, first, 0);

        update_objects(list, ctx).unwrap();

        assert!((list.objects[first].position[0] - 0.7).abs() < 1e-6);
        assert_eq!(list.objects[first].position[1], 0.0);
        assert_eq!(list.objects[first].position[2], 0.0);
        assert_eq!(next_call_frame(list, first), ctx.frame);
    });
}

#[test]
fn life_twenty_nine_dislodges_the_linked_body_before_the_physics() {
    with_game(|list, ctx| {
        let (first, second) = chunk_pair(list, ctx);
        first_update(list, ctx);
        tensile_mut(list, first).life = 28;
        tensile_mut(list, first).enabled = true;
        set_wake(list, ctx, first, 0);
        // Keep the member itself out of the update so only the
        // propagation and the first chunk's physics run.
        set_wake(list, ctx, second, UPDATE_SLEEP_FOREVER);

        update_objects(list, ctx).unwrap();

        assert_eq!(tensile(list, first).life, 29);
        assert_eq!(body::health(&list.objects[first]), 100.0);
        assert_eq!(body::health(&list.objects[second]), 49.0);
        assert_eq!(damage_state(list, second), BODY_DAMAGED);
        assert_eq!(list.objects[first].position[0], 0.0);
        assert_eq!(next_call_frame(list, first), ctx.frame);
    });
}

#[test]
fn the_three_hundred_first_update_collapses_to_rubble_and_walls_the_cell() {
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        list.objects[chunk].position = [100.0, 100.0, 0.0];
        partition::update(list, ctx).unwrap();
        tensile_mut(list, chunk).life = 300;
        tensile_mut(list, chunk).enabled = true;
        let moving =
            condition_bit("MOVING") | condition_bit("FREEFALL") | condition_bit("POST_COLLAPSE");
        list.objects[chunk].module_conditions |= moving;
        first_update(list, ctx);

        assert_eq!(tensile(list, chunk).life, 301);
        assert_eq!(body::health(&list.objects[chunk]), 0.0);
        assert_eq!(damage_state(list, chunk), BODY_RUBBLE);
        assert!(list.objects[chunk].effectively_dead);
        assert_eq!(next_call_frame(list, chunk), UPDATE_SLEEP_FOREVER);
        assert_eq!(list.objects[chunk].module_conditions & moving, 0);
        // `createAWallFromMyFootprint` runs after `setDamageState` made it
        // rubble, and `setTypeAsObstacle` marks rubble as rubble, giving up
        // any cell info.
        let cell = list.pathfinder.cell(10, 10).expect("a cell");
        assert_eq!(cell.kind, CellType::Rubble);
        assert!(cell.info.is_none());
    });
}

#[test]
fn a_shrubbery_at_the_new_position_topples_with_the_inertia() {
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        let shrub = new_object(list, ctx, template(ctx, b"Shrub"), None, 0).unwrap();
        list.objects[chunk].position = [0.0, 0.0, 0.0];
        list.objects[shrub].position = [2.85, 3.8, 0.0];
        partition::update(list, ctx).unwrap();
        {
            let t = tensile_mut(list, chunk);
            t.enabled = true;
            t.links_inited = true;
            t.inertia = [3.0, 4.0, 0.0];
        }

        first_update(list, ctx);

        let inertia = tensile(list, chunk).inertia;
        assert!((inertia[0] - 2.85).abs() < 1e-6);
        assert!((inertia[1] - 3.8).abs() < 1e-6);
        assert_eq!(inertia[2], 0.0);
        let t = topple(list, shrub);
        assert_eq!(t.state, ToppleState::Falling);
        assert_eq!(t.angular_velocity, 2.375);
        assert_eq!(t.angular_acceleration, 4.75 * (20.0 * 0.01));
        assert_eq!(t.options, 1);
        assert!((t.topple_direction[0] - 0.6).abs() < 1e-6);
        assert!((t.topple_direction[1] - 0.8).abs() < 1e-6);
        assert_eq!(t.topple_direction[2], 0.0);
    });
}

#[test]
fn the_constructor_walls_the_origin_before_the_map_position() {
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        list.objects[chunk].position = [100.0, 100.0, 0.0];
        partition::update(list, ctx).unwrap();

        // The constructor's `createAWallFromMyFootprint` ran while the
        // object was still at the origin, before the map placed it.
        let origin = list.pathfinder.cell(0, 0).expect("a cell");
        assert_eq!(origin.kind, CellType::Obstacle);
        assert_eq!(
            origin.info.expect("an obstacle info").obstacle,
            list.objects[chunk].id
        );
        assert_ne!(
            list.pathfinder.cell(10, 10).expect("a cell").kind,
            CellType::Obstacle
        );
    });
}

#[test]
fn a_damaged_member_enables_removes_its_wall_and_runs_physics() {
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        first_update(list, ctx);
        assert!(!tensile(list, chunk).enabled);
        // The constructor's wall is still at the object's current cell.
        assert_eq!(
            list.pathfinder.cell(0, 0).expect("a cell").kind,
            CellType::Obstacle
        );

        set_body_damaged(list, chunk);
        set_wake(list, ctx, chunk, 0);
        update_objects(list, ctx).unwrap();

        assert!(tensile(list, chunk).enabled);
        assert_eq!(tensile(list, chunk).life, 1);
        assert_ne!(
            list.pathfinder.cell(0, 0).expect("a cell").kind,
            CellType::Obstacle
        );
        // It continued past the enable branch into the physics.
        assert_eq!(list.objects[chunk].position, [0.0, 0.0, 0.0]);
        assert_eq!(next_call_frame(list, chunk), ctx.frame);
    });
}

#[test]
fn links_keep_the_record_lows_of_the_iterator_order() {
    with_game(|list, ctx| {
        let names = [b"AvalancheChunk"; 6];
        let mut chunks = Vec::new();
        for name in names {
            chunks.push(new_object(list, ctx, template(ctx, name), None, 0).unwrap());
        }
        // The others stand at increasing distances from chunks[0] in
        // registration order: chunks[i] is i units away. The cell is
        // filled in reverse registration order, so the search discovers
        // chunks[1..=5] oldest first; retail's iterator order reverses
        // that discovery and visits chunks[5] (5 units) down to
        // chunks[1] (1 unit). Every candidate is then a record low, and
        // the four pushes leave chunks[1..=4], nearest first, in the
        // links.
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [5.0, 0.0, 0.0],
        ];
        for (chunk, position) in chunks.iter().zip(positions) {
            list.objects[*chunk].position = position;
        }
        partition::update(list, ctx).unwrap();

        first_update(list, ctx);

        let links = &tensile(list, chunks[0]).links;
        let expected = [
            (list.objects[chunks[1]].id, [1.0, 0.0, 0.0]),
            (list.objects[chunks[2]].id, [2.0, 0.0, 0.0]),
            (list.objects[chunks[3]].id, [3.0, 0.0, 0.0]),
            (list.objects[chunks[4]].id, [4.0, 0.0, 0.0]),
        ];
        for (link, (id, tensor)) in links.iter().zip(expected) {
            assert_eq!(link.id, id);
            assert_eq!(link.tensor, tensor);
        }
        // The farthest candidate falls off the four links.
        assert!(links
            .iter()
            .all(|link| link.id != list.objects[chunks[5]].id));
    });
}

/// A strict record-low comparison keeps the first of equal distances in
/// iterator order: the newer of the tied candidates. The tie does not
/// push a second link, so only the distinct farther candidate follows.
#[test]
fn equal_distances_keep_the_first_candidate_in_iterator_order() {
    with_game(|list, ctx| {
        let chunks = [
            new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap(),
            new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap(),
            new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap(),
            new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap(),
        ];
        // Registered oldest to newest; the cell fills newest first and
        // the search discovers the oldest first, so retail's iterator
        // order visits far (5), newer tie (3), older tie (3).
        let positions = [
            [0.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [5.0, 0.0, 0.0],
        ];
        for (chunk, position) in chunks.iter().zip(positions) {
            list.objects[*chunk].position = position;
        }
        partition::update(list, ctx).unwrap();

        first_update(list, ctx);

        let links = &tensile(list, chunks[0]).links;
        assert_eq!(links[0].id, list.objects[chunks[2]].id);
        assert_eq!(links[0].tensor, [3.0, 0.0, 0.0]);
        assert_eq!(links[1].id, list.objects[chunks[3]].id);
        assert_eq!(links[1].tensor, [5.0, 0.0, 0.0]);
        assert_eq!(links[2], TensileLink::default());
        assert_eq!(links[3], TensileLink::default());
        assert_ne!(links[0].id, list.objects[chunks[1]].id);
    });
}

#[test]
fn the_orientation_is_the_modules_single_logic_draw() {
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        list.objects[chunk].position = [100.0, 100.0, 0.0];
        partition::update(list, ctx).unwrap();
        // Frame 0 schedules the first update for frame 1.
        update_objects(list, ctx).unwrap();
        let mut expected = (*ctx.random).clone();
        let angle = expected.real_f32(-std::f32::consts::PI, std::f32::consts::PI);
        assert_ne!(ctx.random.state(), expected.state());

        update_objects(list, ctx).unwrap();

        assert_eq!(ctx.random.state(), expected.state());
        assert!((list.objects[chunk].orientation - angle).abs() < 1e-6);
    });
}

#[test]
fn the_condition_boundaries_follow_the_life() {
    // A fall of ten units sets FREEFALL while life is under 100.
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        list.objects[chunk].position = [100.0, 100.0, 10.0];
        partition::update(list, ctx).unwrap();
        let t = tensile_mut(list, chunk);
        t.enabled = true;
        t.links_inited = true;
        first_update(list, ctx);
        let conditions = list.objects[chunk].module_conditions;
        assert_ne!(conditions & condition_bit("POST_COLLAPSE"), 0);
        assert_ne!(conditions & condition_bit("MOVING"), 0);
        assert_ne!(conditions & condition_bit("FREEFALL"), 0);
    });
    // At life 100 MOVING stays and FREEFALL clears.
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        list.objects[chunk].position = [100.0, 100.0, 10.0];
        partition::update(list, ctx).unwrap();
        let t = tensile_mut(list, chunk);
        t.enabled = true;
        t.links_inited = true;
        t.life = 99;
        first_update(list, ctx);
        let conditions = list.objects[chunk].module_conditions;
        assert_ne!(conditions & condition_bit("MOVING"), 0);
        assert_eq!(conditions & condition_bit("FREEFALL"), 0);
    });
    // At life 200 MOVING clears too.
    with_game(|list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        list.objects[chunk].position = [100.0, 100.0, 10.0];
        partition::update(list, ctx).unwrap();
        let t = tensile_mut(list, chunk);
        t.enabled = true;
        t.links_inited = true;
        t.life = 199;
        first_update(list, ctx);
        let conditions = list.objects[chunk].module_conditions;
        assert_eq!(conditions & condition_bit("MOVING"), 0);
        assert_eq!(conditions & condition_bit("FREEFALL"), 0);
    });
}

#[test]
fn the_slope_term_adds_the_ground_normal_before_friction() {
    let mut height_map = flat_height_map();
    // A ramp rising by eight raw height units per cell.
    for y in 0..21 {
        for x in 0..21 {
            height_map.data[y * 21 + x] = 20 + 8 * x as u8;
        }
    }
    with_height_map(height_map, |list, ctx| {
        let chunk = new_object(list, ctx, template(ctx, b"AvalancheChunk"), None, 0).unwrap();
        list.objects[chunk].position = [100.0, 100.0, 0.0];
        partition::update(list, ctx).unwrap();
        let t = tensile_mut(list, chunk);
        t.enabled = true;
        t.links_inited = true;

        first_update(list, ctx);

        // At x=100 the samples around the point give delta_x = 16 and
        // no y slope; run is 32, so the normal is [-16, 0, 32] /
        // sqrt(16^2 + 32^2).
        let cross = [-32.0f32 * 16.0, 0.0, 32.0f32 * 32.0];
        let oolen = 1.0 / (cross[0] * cross[0] + cross[2] * cross[2]).sqrt();
        let normal = [cross[0] * oolen, 0.0, cross[2] * oolen];
        let expected_x = 100.0 + normal[0] * (1.3 - normal[2]) * 0.95;
        assert!((list.objects[chunk].position[0] - expected_x).abs() < 1e-5);
    });
}
