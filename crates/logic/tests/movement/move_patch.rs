// `AIUpdateInterface::computePath`'s `patchPath` fallback and its failure:
// a stuck unit patches around what blocks its old path, or gives the path
// up for a second, and a unit with no old path takes the closest one. The
// patch cases go through the pathfinder's queue with the unit still
// waiting for its path; a move state's own repath starts the move again
// and clears the stale stuck flag, which the last test covers.
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_move_to_position;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiState, AiStateId, CommandSource, LocomotorGoalType, ModuleState, MoveToState,
};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::pathfind::path::Path;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 20
  Acceleration = 100
  Braking = 100
  TurnRate = 180
  CloseEnoughDist = 5
End
Object Walker
  KindOf = VEHICLE
  VisionRange = 0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
";

const CELL: f32 = pathfind::PATHFIND_CELL_SIZE_F;

/// A 21x21 flat map whose height-map cliff bits mark `cliffs`, and a game
/// whose pathfinder classified it.
fn with_map<F>(cliffs: &[[i32; 2]], f: F)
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

    let flip_state_width = (21 + 7) / 8;
    let mut cell_cliff_state = vec![0u8; (21 * flip_state_width) as usize];
    for &[x, y] in cliffs {
        let at = (y * flip_state_width + (x >> 3)) as usize;
        cell_cliff_state[at] |= 1 << (x & 7);
    }
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        flip_state_width,
        cell_cliff_state,
        ..WorldHeightMap::default()
    };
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
    f(&mut list, &mut ctx);
}

fn ai_state(list: &mut ObjectList, object: usize) -> &mut AiState {
    let module = pathfind::ai_module(list, object).expect("an AI update module");
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI update module"),
    }
}

/// The move-to state a unit advanced by `ai_move_to_position` is in.
fn move_state(list: &mut ObjectList, object: usize) -> &mut MoveToState {
    let machine = ai_state(list, object).machine.as_mut().expect("a machine");
    match &mut machine.state {
        AiStateId::MoveTo(state) => state,
        _ => unreachable!("a move-to state"),
    }
}

/// A path along `nodes` in order, as the pathfinder lays one out.
fn path_along(nodes: &[[f32; 3]]) -> Path {
    let mut path = Path::default();
    for &position in nodes.iter().rev() {
        path.prepend_node(position, LAYER_GROUND);
    }
    path
}

/// The pathfinder cell holding a position (all coordinates are
/// non-negative here).
fn cell_of(position: [f32; 3]) -> [i32; 2] {
    [
        (position[0] / CELL).floor() as i32,
        (position[1] / CELL).floor() as i32,
    ]
}

/// The unit is at A (cell 10,10); its old path goes to C through B (cell
/// 11,10), where an ally stands at rest. The backward scan stops at B,
/// and the A* reaches C the long way: the new path ends at C and does not
/// pass through B. The unit is already waiting for a path, as when the
/// pathfinder's queue runs behind, so the stuck flags are still set when
/// the queued `doPathfind` runs (a state repath would clear them first).
#[test]
fn patch_goes_around_a_blocked_midpoint() {
    with_map(&[], |list, ctx| {
        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        let ally = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [100.0, 100.0, 0.0]).unwrap();
        set_position(list, ctx, ally, [115.0, 105.0, 0.0]).unwrap();

        // The old path's nodes are the pathfinder's cell centers, as a
        // real path's are (the first is the unit's position).
        let old = path_along(&[
            [100.0, 100.0, 0.0],
            [115.0, 105.0, 0.0],
            [125.0, 105.0, 0.0],
        ]);
        let module = pathfind::ai_module(list, unit).expect("an AI update module");
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [125.0, 105.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        move_state(list, unit).waiting_for_path = true;
        {
            let ai = ai_state(list, unit);
            ai.path = Some(old);
            ai.waiting_for_path = true;
            ai.requested_destination = [125.0, 105.0, 0.0];
            ai.is_final_goal = true;
            ai.is_attack_path = false;
            ai.is_safe_path = false;
            ai.is_blocked = true;
            ai.is_blocked_and_stuck = true;
            ai.path_timestamp = 0;
            ai.locomotor_goal = LocomotorGoalType::None;
        }
        let id = list.objects[unit].id;
        if !list.pathfinder.queue.contains(&id) {
            list.pathfinder.queue.push(id);
        }

        let mut patched = false;
        for _ in 0..6 {
            update_objects(list, ctx).expect("the patch keeps the frame alive");
            let ai = ai_state(list, unit);
            if let Some(path) = &ai.path {
                if let Some(last) = path.last() {
                    if cell_of(path.nodes[last].position) == [12, 10] && path.nodes.len() > 1 {
                        patched = true;
                        break;
                    }
                }
            }
        }
        let ai = ai_state(list, unit);
        assert!(
            patched,
            "no path was patched to C: path={:?} queue={} ts={} waiting={} blocked={}",
            ai.path,
            ai.queue_for_path_frame,
            ai.path_timestamp,
            ai.waiting_for_path,
            ai.is_blocked_and_stuck,
        );
        let path = ai_state(list, unit).path.clone().expect("a patched path");
        let last = &path.nodes[path.last().expect("a node")];
        assert_eq!(cell_of(last.position), [12, 10]);
        assert!(
            path.nodes
                .iter()
                .all(|node| cell_of(node.position) != [11, 10]),
            "the patched path still goes through B: {:?}",
            path.nodes
        );
    });
}

/// A move that sees the previous frame's stuck flag requests its path,
/// then clears the flag as it starts the move again (EA's
/// `friendStartingMove`), so the queued search finds a fresh path rather
/// than patching the old one. The old path here detours through D
/// (13,12); a patch would keep that tail, while a fresh path to C
/// (13,10) goes straight there.
#[test]
fn a_repath_clears_the_stale_stuck_flag_instead_of_patching() {
    with_map(&[], |list, ctx| {
        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [105.0, 105.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, unit).expect("an AI update module");
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [135.0, 105.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        let old = path_along(&[
            [105.0, 105.0, 0.0],
            [105.0, 125.0, 0.0],
            [135.0, 125.0, 0.0],
            [135.0, 105.0, 0.0],
        ]);
        move_state(list, unit).waiting_for_path = false;
        {
            let ai = ai_state(list, unit);
            ai.path = Some(old);
            ai.waiting_for_path = false;
            ai.requested_destination = [135.0, 105.0, 0.0];
            ai.is_final_goal = true;
            ai.is_attack_path = false;
            ai.is_safe_path = false;
            ai.is_blocked = true;
            ai.is_blocked_and_stuck = true;
            ai.path_timestamp = 0;
            ai.locomotor_goal = LocomotorGoalType::None;
        }

        // The unit's AI was woken for the next frame (wake-up is never
        // same-frame), so the first update only advances the clock; on
        // the second the state requests the path (queued) and starts the
        // move, clearing the stale flag before physics and the queue.
        update_objects(list, ctx).expect("the wake-up frame keeps the frame alive");
        update_objects(list, ctx).expect("the repath keeps the frame alive");
        let ai = ai_state(list, unit);
        assert!(
            !ai.is_blocked_and_stuck,
            "the repath kept the stale stuck flag"
        );
        let path = ai.path.clone().expect("a fresh path");
        let last = &path.nodes[path.last().expect("a node")];
        assert_eq!(cell_of(last.position), [13, 10]);
        assert!(
            path.nodes
                .iter()
                .all(|node| cell_of(node.position) != [13, 12]),
            "the repath patched the old detour instead of finding a fresh path: {:?}",
            path.nodes
        );
    });
}

/// Every cell around the old path's cells is a cliff, so the A* cannot
/// leave A: the patch fails, the old path goes, the unit waits 30 frames,
/// and the retry then takes the closest path.
#[test]
fn failed_patch_keeps_the_frame_alive_and_retries_after_30_frames() {
    let mut cliffs = Vec::new();
    for x in 9..=13 {
        for y in 9..=11 {
            // A (10,10) and C (12,10) stay clear; B and the ring are
            // impassable, so A has no passable neighbor.
            if (x, y) != (10, 10) && (x, y) != (12, 10) {
                cliffs.push([x, y]);
            }
        }
    }
    with_map(&cliffs, |list, ctx| {
        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [105.0, 105.0, 0.0]).unwrap();

        let old = path_along(&[
            [105.0, 105.0, 0.0],
            [115.0, 105.0, 0.0],
            [125.0, 105.0, 0.0],
        ]);
        let module = pathfind::ai_module(list, unit).expect("an AI update module");
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [125.0, 105.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        move_state(list, unit).waiting_for_path = true;
        {
            let ai = ai_state(list, unit);
            ai.path = Some(old);
            ai.waiting_for_path = true;
            ai.requested_destination = [125.0, 105.0, 0.0];
            ai.is_final_goal = true;
            ai.is_attack_path = false;
            ai.is_safe_path = false;
            ai.is_blocked = true;
            ai.is_blocked_and_stuck = true;
            ai.path_timestamp = 0;
            ai.locomotor_goal = LocomotorGoalType::None;
        }
        let id = list.objects[unit].id;
        if !list.pathfinder.queue.contains(&id) {
            list.pathfinder.queue.push(id);
        }

        let mut failure_frame = None;
        for _ in 0..6 {
            update_objects(list, ctx).expect("a failed patch keeps the frame alive");
            let ai = ai_state(list, unit);
            if ai.path.is_none() && ai.queue_for_path_frame != 0 {
                failure_frame = Some(ctx.frame - 1);
                break;
            }
        }
        let failure_frame = failure_frame.expect("the patch did not fail");
        {
            let ai = ai_state(list, unit);
            assert!(ai.path.is_none(), "the old path was kept");
            assert_eq!(
                ai.queue_for_path_frame,
                failure_frame + 30,
                "the retry was not queued a second later"
            );
            assert_eq!(ai.locomotor_goal, LocomotorGoalType::None);
            assert!(!ai.is_blocked);
            assert!(!ai.is_blocked_and_stuck);
        }

        // The queue is asked again on the thirtieth frame, which is this
        // unit's only way to path while it waits.
        for _ in 0..30 {
            update_objects(list, ctx).expect("the retry keeps the frame alive");
        }
        let ai = ai_state(list, unit);
        assert_eq!(
            ai.path_timestamp,
            failure_frame + 30,
            "the pathfinder's queue was not retried after 30 frames"
        );
        assert_eq!(ai.queue_for_path_frame, 0);
    });
}

/// A stuck unit with no old path passes a valid destination to
/// `patchPath` (which has nothing to patch) and then, with no old path
/// either, takes the closest path instead, as `findClosestPath` does.
/// The destination's own cell here is valid grass beyond a cliff wall,
/// so the pre-patch stop (which only fired for a valid destination)
/// would have turned this frame into an error.
#[test]
fn no_old_path_uses_find_closest_path() {
    let cliffs: Vec<[i32; 2]> = (0..=20).map(|y| [14, y]).collect();
    with_map(&cliffs, |list, ctx| {
        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [105.0, 105.0, 0.0]).unwrap();
        // A valid cell on the far side of the wall at x = 14.
        let blocked = [165.0, 105.0, 0.0];
        {
            let ai = ai_state(list, unit);
            ai.path = None;
            ai.waiting_for_path = true;
            ai.requested_destination = blocked;
            ai.is_final_goal = true;
            ai.is_attack_path = false;
            ai.is_safe_path = false;
            ai.is_blocked = false;
            ai.is_blocked_and_stuck = true;
            ai.path_timestamp = 0;
            ai.retry_path = false;
            ai.locomotor_goal = LocomotorGoalType::None;
        }
        let id = list.objects[unit].id;
        list.pathfinder.queue.push(id);

        let mut found = false;
        for _ in 0..6 {
            update_objects(list, ctx).expect("the closest path keeps the frame alive");
            let ai = ai_state(list, unit);
            if ai.path.is_some() {
                found = true;
                break;
            }
        }
        assert!(found, "no closest path was found");
        let ai = ai_state(list, unit);
        assert!(ai.retry_path);
        assert_ne!(
            ai.requested_destination, blocked,
            "the requested destination did not move off the blocked cell"
        );
        let path = ai.path.clone().expect("a closest path");
        let last = &path.nodes[path.last().expect("a node")];
        assert_ne!(cell_of(last.position), [16, 10]);
    });
}
