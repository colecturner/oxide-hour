use super::*;
use crate::ai::attack::is_attack_view_blocked_at;
use crate::body::BodyGlobals;
use crate::frame::update_objects;
use crate::minefield::MinefieldGlobals;
use crate::object::{new_object, set_layer, set_position};
use crate::pathfind::{add_object_to_pathfind_map, new_map as build_map};
use crate::player::{NewGameContext, PlayerList};
use crate::team::TeamFactory;
use crate::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// A flat height map whose largest boundary gives the pathfinder the
/// cells `0..=19` by `0..=11`.
const MAP_WIDTH: i32 = 21;
const MAP_HEIGHT: i32 = 13;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Attacker
  KindOf = ATTACK_NEEDS_LINE_OF_SIGHT IMMOBILE
  Body = ActiveBody ModuleTag_Body
MaxHealth = 100
InitialHealth = 100
  End
End
Object Victim
  KindOf = INFANTRY
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
MaxHealth = 100
InitialHealth = 100
  End
End
Object Block
  KindOf = STRUCTURE IMMOBILE
  Geometry = BOX
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 10
  Body = ActiveBody ModuleTag_Body
MaxHealth = 100
InitialHealth = 100
  End
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Walker
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
MaxHealth = 100
InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object GlassBlock
  KindOf = STRUCTURE IMMOBILE CAN_SEE_THROUGH_STRUCTURE
  Geometry = BOX
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 10
  Body = ActiveBody ModuleTag_Body
MaxHealth = 100
InitialHealth = 100
  End
End
";

fn cell_center([x, y]: [i32; 2]) -> [f32; 3] {
    [
        x as f32 * PATHFIND_CELL_SIZE_F + PATHFIND_CELL_SIZE_F / 2.0,
        y as f32 * PATHFIND_CELL_SIZE_F + PATHFIND_CELL_SIZE_F / 2.0,
        0.0,
    ]
}

fn flat_map() -> WorldHeightMap {
    WorldHeightMap {
        width: MAP_WIDTH,
        height: MAP_HEIGHT,
        data: vec![0; (MAP_WIDTH * MAP_HEIGHT) as usize],
        boundaries: vec![(MAP_WIDTH - 1, MAP_HEIGHT - 1)],
        ..WorldHeightMap::default()
    }
}

/// A game whose terrain is flat, with the objects the tests use, and
/// an empty pathfinder map for the test to lay out.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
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
    let height_map = flat_map();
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
        ai_data: data.active_ai_data(),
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
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a test template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn spawn_cell(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    cell: [i32; 2],
    z: f32,
) -> usize {
    let [x, y, _] = cell_center(cell);
    spawn(list, ctx, name, [x, y, z])
}

/// A real structure whose footprint marks just its own cell.
fn obstacle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    cell: [i32; 2],
) -> usize {
    let object = spawn_cell(list, ctx, name, cell, 0.0);
    add_object_to_pathfind_map(list, ctx, object);
    object
}

/// A bridge layer from `from_x` to `to_x` across the whole map at a
/// height of 20, made as the terrain logic makes one, then classified
/// with the rest of the map.
fn add_bridge(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, from_x: f32, to_x: f32) -> u8 {
    let far_y = (MAP_HEIGHT - 2) as f32 * PATHFIND_CELL_SIZE_F;
    let info = BridgeInfo {
        from: [from_x, far_y / 2.0, 20.0],
        to: [to_x, far_y / 2.0, 20.0],
        bridge_width: far_y,
        from_left: [from_x, 0.0, 20.0],
        from_right: [from_x, far_y, 20.0],
        to_left: [to_x, 0.0, 20.0],
        to_right: [to_x, far_y, 20.0],
    };
    let mut bridge = Bridge::new(b"TestBridge".to_vec(), info);
    let layer = list.pathfinder.add_bridge(list.bridges.len());
    assert_ne!(layer, LAYER_GROUND, "an unused bridge layer");
    bridge.layer = layer;
    list.bridges.push(bridge);
    build_map(list, ctx);
    layer
}

/// `Pathfinder::isAttackViewBlockedByObstacle` through the AI entry
/// point: the attacker needs the sight and is immobile, so the terrain
/// line is skipped and only the obstacles decide.
fn blocked(list: &ObjectList, ctx: &NewObjectContext<'_>, attacker: usize, victim: usize) -> bool {
    is_attack_view_blocked_at(
        list,
        ctx,
        attacker,
        list.objects[attacker].position,
        victim,
        list.objects[victim].position,
    )
    .expect("line of sight")
}

/// Retail keeps a search's costs in `UnsignedShort`s: a step past
/// 65535 wraps, and the cheap-looking cell goes to the open list's
/// head ahead of every honest cost (replay 12-11-35 frame 4665).
#[test]
fn search_costs_wrap_at_sixteen_bits() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let object = spawn_cell(list, ctx, b"Victim", [2, 5], 0.0);
        let pf = &mut list.pathfinder;
        pf.set_all_passable(true);
        let (from, to) = (pf.index(2, 5).unwrap(), pf.index(3, 5).unwrap());
        let (goal, other) = (pf.index(10, 5).unwrap(), pf.index(15, 5).unwrap());
        for cell in [from, goal, other] {
            assert!(pf.allocate(cell));
        }
        pf.info_mut(from).cost_so_far = 65_530;
        pf.info_mut(other).total_cost = 100;
        pf.put_on_sorted_open_list(other);
        let s = Searcher {
            object,
            ignore: INVALID_ID,
            surfaces: surface!("GROUND"),
            crusher: false,
            is_human: false,
            radius: 0,
            center: true,
            infantry: is_infantry(list, ctx, object),
        };
        let ret = examine_cell_on_line(
            list,
            ctx,
            &s,
            LAYER_GROUND,
            Some([2, 5]),
            [3, 5],
            [10, 5],
            None,
        );
        assert_eq!(ret, 0);
        let pf = &list.pathfinder;
        // 65530 + 5 for the half step, then 70 to the goal.
        assert_eq!(pf.info(to).cost_so_far, 65_535);
        assert_eq!(pf.info(to).total_cost, (65_535u32 + 70) as u16);
        assert_eq!(pf.open_list, Some(to));
    });
}

/// A line walk's step from one ground cell to the next, as
/// `examine_neighboring_cells` makes it.
fn line_step(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    cells: [usize; 2],
    places: [[i32; 2]; 2],
) -> i32 {
    let known = Some((Some(cells[0]), cells[1]));
    examine_cell_on_line(
        list,
        ctx,
        s,
        LAYER_GROUND,
        Some(places[0]),
        places[1],
        [10, 5],
        known,
    )
}

/// A search remembers each ground cell's line verdict: a cell already
/// on the open list at no more than the step's cost only loses its
/// blocked-by-ally mark. The verdict holds only while the blocks'
/// passable marks stay as they were: a block marked impassable stops
/// the next walk at its cell.
#[test]
fn a_line_verdict_lasts_while_the_blocks_stay_passable() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let object = spawn_cell(list, ctx, b"Victim", [2, 5], 0.0);
        let pf = &mut list.pathfinder;
        pf.set_all_passable(true);
        let (from, to) = (pf.index(2, 5).unwrap(), pf.index(3, 5).unwrap());
        assert!(pf.allocate(from));
        pf.open_with(from);
        let s = Searcher {
            object,
            ignore: INVALID_ID,
            surfaces: surface!("GROUND"),
            crusher: false,
            is_human: false,
            radius: 0,
            center: true,
            infantry: is_infantry(list, ctx, object),
        };
        let step = [[2, 5], [3, 5]];
        assert_eq!(line_step(list, ctx, &s, [from, to], step), 0);
        let pf = &mut list.pathfinder;
        assert_eq!(pf.cells[to].movement.line, LINE_PASS);
        assert!(pf.info(to).open);
        pf.set_blocked_by_ally(to, true);
        assert_eq!(line_step(list, ctx, &s, [from, to], step), 0);
        assert!(!list.pathfinder.is_blocked_by_ally(to));
        list.pathfinder.set_passable(3, 5, false);
        assert_eq!(line_step(list, ctx, &s, [from, to], step), 1);
    });
}

#[test]
fn a_ground_view_keeps_its_ignore_rules() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let attacker = spawn_cell(list, ctx, b"Attacker", [1, 5], 0.0);
        let victim = spawn_cell(list, ctx, b"Victim", [15, 5], 0.0);
        update_objects(list, ctx).unwrap();
        assert!(!blocked(list, ctx, attacker, victim));

        // Transparent obstacles are seen through.
        obstacle(list, ctx, b"GlassBlock", [8, 5]);
        assert!(!blocked(list, ctx, attacker, victim));

        // So is the object holding the victim's cell.
        obstacle(list, ctx, b"Block", [15, 5]);
        assert!(!blocked(list, ctx, attacker, victim));

        // Any other obstacle still blocks.
        obstacle(list, ctx, b"Block", [9, 5]);
        assert!(blocked(list, ctx, attacker, victim));
    });
}

/// `groundCellsCallback` measures a cell's width on the cell's own
/// layer: a line walked on a bridge's layer that steps off the deck
/// reads the ground, where a narrow cell stops the line (Kana, frame
/// 6877).
#[test]
fn a_ground_line_off_a_bridge_measures_the_grounds_width() {
    with_game(|list, ctx| {
        // The deck covers cells 0 to 5; the ground under its end is
        // water, which the deck spans.
        let deck = add_bridge(list, ctx, 2.0, 54.0);
        let pf = &mut list.pathfinder;
        let under = pf.index(5, 5).unwrap();
        pf.c_mut(under).kind = CellType::Water;
        pf.set_all_passable(true);
        let (from, goal) = (pf.on(deck, 5, 5).unwrap(), pf.index(15, 5).unwrap());
        assert_ne!(pf.layer_of(from), LAYER_GROUND);
        assert!(pf.allocate(from));
        assert!(pf.allocate(goal));
        let to = pf.on(deck, 6, 5).expect("the ground past the deck");
        assert_eq!(pf.layer_of(to), LAYER_GROUND);
        // Measured on the deck the water is spanned; on the ground it
        // narrows the cell.
        assert_eq!(clear_cell_for_diameter(list, ctx, false, 6, 5, deck, 2), 2);
        assert!(clear_cell_for_diameter(list, ctx, false, 6, 5, LAYER_GROUND, 2) < 2);
        let ret =
            examine_ground_cell_on_line(list, ctx, deck, Some([5, 5]), [6, 5], false, 2, goal);
        assert_eq!(ret, 1, "the narrow ground cell stops the line");
    });
}

/// `chooseBestLocomotorForPosition` reads `getCell(layer, x, y)`: a unit
/// on a bridge sees the deck's clear cell, not the cliff or impassable
/// ground beneath it. Retail crafted d6 frame 13979: a saboteur
/// crossing a bridge keeps its legs where the ground cell below is a
/// cliff; the port switched it to its climbing locomotor.
#[test]
fn the_locomotor_surfaces_on_a_bridge_are_the_decks() {
    with_game(|list, ctx| {
        let deck = add_bridge(list, ctx, 2.0, 54.0);
        let pf = &mut list.pathfinder;
        let under = pf.index(3, 5).unwrap();
        pf.c_mut(under).kind = CellType::Cliff;
        let (x, y) = (35.0, 55.0);
        let ground = surface!("GROUND");
        let deck_surfaces = pf.valid_surfaces_at(deck, x, y).unwrap();
        assert_ne!(deck_surfaces & ground, 0, "the deck is clear");
        let below = pf.valid_surfaces_at(LAYER_GROUND, x, y).unwrap();
        assert_eq!(below & ground, 0, "the ground beneath is a cliff");
    });
}

/// `Pathfinder::adjustDestination` with a group's destination: when no
/// cell is cheap enough to reach from the group's destination, retail
/// adjusts again as for a lone unit ("Didn't work, so just do simple
/// adjust"), so the destination still snaps to a claimable cell
/// (replay 00-03-45 frame 5697).
#[test]
fn a_failed_group_adjust_falls_back_to_a_simple_one() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        // The group's destination is walled in, so no path from it
        // reaches any cell outside.
        for x in 14..=16 {
            for y in 4..=6 {
                if [x, y] != [15, 5] {
                    obstacle(list, ctx, b"Block", [x, y]);
                }
            }
        }
        let walker = spawn_cell(list, ctx, b"Walker", [3, 5], 0.0);
        let group_dest = cell_center([15, 5]);
        let mut dest = [83.0, 52.0, 0.0];
        let adjusted = super::super::destination::adjust_destination_for_group(
            list, ctx, walker, &mut dest, group_dest,
        )
        .unwrap();
        assert!(adjusted, "the simple adjust finds the destination's cell");
        assert_eq!(dest, cell_center([8, 5]));
    });
}

/// `Pathfinder::checkPathCost` that runs out of cell infos returns at
/// once, leaving its open and closed lists as they are: their cells
/// keep their infos, which `releaseInfo` refuses to give back while
/// they are on a list, so the pool stays short (ShockWave crafted b7
/// frame 19856, where a unit's old goal cells, left on such lists, were
/// not freed when it took a new goal).
#[test]
fn a_path_cost_out_of_cell_infos_leaves_its_lists() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let walker = spawn_cell(list, ctx, b"Walker", [3, 5], 0.0);
        // Room for the goal, the start and one neighbour.
        list.pathfinder.infos_in_use = super::super::CELL_INFOS_TO_ALLOCATE - 3;
        let cost =
            check_path_cost(list, ctx, walker, cell_center([3, 5]), cell_center([15, 5])).unwrap();
        assert!(
            cost < 0x7fff_0000,
            "the cells counted before the pool ran out"
        );
        let pf = &mut list.pathfinder;
        let full = super::super::CELL_INFOS_TO_ALLOCATE;
        assert_eq!(pf.infos_in_use, full);
        let (open, closed) = (pf.open_list, pf.closed_list);
        assert!(open.is_some() && closed.is_some(), "both lists left");
        for (head, on_open) in [(open, true), (closed, false)] {
            let mut at = head;
            while let Some(cell) = at {
                pf.release(cell);
                let info = pf.c(cell).info.expect("a listed cell keeps its info");
                assert_eq!((info.open, info.closed), (on_open, !on_open));
                at = info.next_open.get().and_then(|s| pf.slot_cell(s));
            }
        }
        assert_eq!(pf.infos_in_use, full, "no listed info is given back");
    });
}

/// patchPath out of cell infos for its candidate goal returns with its
/// start cell left on the open list, info and all
/// (`AIPathfind.cpp:10483-10485`); the port used to clean the lists.
#[test]
fn a_patch_out_of_cell_infos_leaves_its_start_on_the_open_list() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let walker = spawn_cell(list, ctx, b"Walker", [3, 5], 0.0);
        let mut original = Path::default();
        for cell in [[9, 5], [6, 5], [3, 5]] {
            original.prepend_node(cell_center(cell), LAYER_GROUND);
        }
        let full = super::super::CELL_INFOS_TO_ALLOCATE;
        let start = list.pathfinder.on(LAYER_GROUND, 3, 5).unwrap();
        // Room for the start cell's info only, so the candidate goal's fails.
        let start_has_info = list.pathfinder.c(start).info.is_some();
        list.pathfinder.infos_in_use = full - usize::from(!start_has_info);
        let patched = patch_path(
            list,
            ctx,
            walker,
            surface!("GROUND"),
            false,
            &original,
            false,
        )
        .unwrap();
        assert!(patched.is_none());
        let pf = &mut list.pathfinder;
        assert_eq!(pf.infos_in_use, full);
        assert_eq!(pf.open_list, Some(start), "the start cell stays open");
        pf.release(start);
        let info = pf.c(start).info.expect("an open cell keeps its info");
        assert!(info.open);
        assert_eq!(pf.infos_in_use, full, "the open start's info is kept");
    });
}

/// A search out of cell infos leaves its lists' cells flagged and
/// linked. When a later search takes such a cell off its open list,
/// `removeFromOpenList` makes the old cell's neighbour the list's head
/// (`AIPathfind.cpp:1564-1580`), and `putOnSortedOpenList` walks that
/// list from then on (`AIPathfind.cpp:1511-1559`). The port's cost
/// runs still described the new search's cells and put cells after
/// them instead.
#[test]
fn an_open_list_joined_to_a_stale_list_is_walked() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let pf = &mut list.pathfinder;
        let cell = |pf: &Pathfinder, x| pf.on(LAYER_GROUND, x, 5).unwrap();
        let [old1, old2, new1, new2, new3] = [1, 2, 3, 4, 5].map(|x| cell(pf, x));
        let cost = |pf: &mut Pathfinder, at, total| {
            assert!(pf.allocate(at));
            pf.info_mut(at).total_cost = total;
        };
        // A search abandoned with old1 (30) then old2 (40) still open.
        cost(pf, old1, 30);
        pf.open_with(old1);
        pf.info_mut(old1).open = true;
        cost(pf, old2, 40);
        pf.put_on_sorted_open_list(old2);
        pf.open_list = None;
        // The next search: new1 (10) and new2 (20).
        cost(pf, new1, 10);
        pf.open_with(new1);
        pf.info_mut(new1).open = true;
        cost(pf, new2, 20);
        pf.put_on_sorted_open_list(new2);
        // old1 is reached again: off the list, which is now old2's.
        pf.remove_from_open_list(old1);
        assert_eq!(pf.open_list, Some(old2));
        pf.info_mut(old1).total_cost = 30;
        pf.put_on_sorted_open_list(old1);
        cost(pf, new3, 35);
        pf.put_on_sorted_open_list(new3);
        let mut order = Vec::new();
        let mut at = pf.open_list;
        while let Some(c) = at {
            order.push(c);
            at = pf.next_open(c);
        }
        assert_eq!(order, [old1, new3, old2]);
    });
}

/// The infos are a pool (`AIPathfind.cpp:1105-1197`): a released one
/// heads the free list and is the next taken, and the list links are
/// pointers to infos. A search out of infos leaves old1 linked to
/// old2; once old2's info goes back and a new cell takes it, taking
/// old1 off the open list (`AIPathfind.cpp:1564-1580`) writes into
/// the new cell's info and makes that cell the list's head. The port
/// linked cells, found old2 without an info and panicked (b7 at frame
/// 23070).
#[test]
fn a_stale_open_link_reaches_the_info_that_reused_its_slot() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let pf = &mut list.pathfinder;
        let cell = |pf: &Pathfinder, x| pf.on(LAYER_GROUND, x, 5).unwrap();
        let [old1, old2, new1, other] = [1, 2, 3, 4].map(|x| cell(pf, x));
        for at in [old1, old2] {
            assert!(pf.allocate(at));
            pf.info_mut(at).total_cost = 30;
        }
        pf.open_with(old1);
        pf.info_mut(old1).open = true;
        pf.put_on_sorted_open_list(old2);
        pf.open_list = None;
        // old2 leaves the abandoned list and gives its info back.
        let slot = pf.info(old2).slot;
        let info = pf.info_mut(old2);
        (info.prev_open, info.open) = (Link::NONE, false);
        pf.release(old2);
        assert!(pf.c(old2).info.is_none());
        // new1 takes the same info.
        assert!(pf.allocate(new1));
        assert_eq!(
            pf.info(new1).slot,
            slot,
            "the last given back is taken first"
        );
        assert!(pf.allocate(other));
        let other_link = pf.link(other);
        pf.info_mut(new1).prev_open = other_link;
        pf.remove_from_open_list(old1);
        assert_eq!(pf.open_list, Some(new1));
        assert_eq!(pf.info(new1).prev_open, Link::NONE);
        assert!(pf.open_runs.stale());
    });
}

/// A closed list that reaches a cell whose info went back to the pool,
/// where retail dereferences null, switches to the crash-fixed
/// pathfinding (community `PathfindCell.cpp:720-735`): the lists are
/// let go, every cell gives back what it can, and an obstacle that got
/// no info is cleared (`AIPathfind.cpp:116-145`). The port panicked
/// reading the cell's info (b7 at frame 29974).
#[test]
fn a_closed_list_reaching_a_cell_without_an_info_switches_to_the_fixed_pathfinding() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let pf = &mut list.pathfinder;
        let cell = |pf: &Pathfinder, x| pf.on(LAYER_GROUND, x, 5).unwrap();
        let [a, b, orphan] = [1, 2, 6].map(|x| cell(pf, x));
        for at in [a, b] {
            assert!(pf.allocate(at));
        }
        pf.put_on_closed_list(b);
        pf.put_on_closed_list(a);
        assert_eq!(pf.next_open(a), Some(b));
        // b leaves without its neighbour knowing, and gives back its info.
        let info = pf.info_mut(b);
        (info.prev_open, info.next_open, info.closed) = (Link::NONE, Link::NONE, false);
        pf.release(b);
        assert!(pf.c(b).info.is_none());
        // An obstacle that found no info left.
        let [ox, oy] = pf.xy(orphan);
        let o = pf.get(ox, oy);
        o.kind = CellType::Obstacle;
        o.own.set_obstacle(7, false, false);
        pf.clean_open_and_closed_lists();
        assert!(pf.failover.use_fixed);
        assert!(!pf.failover.force_clean);
        assert!(pf.failover.announce);
        assert_eq!((pf.open_list, pf.closed_list), (None, None));
        assert!(pf.c(a).info.is_none(), "the cleanup gives back a's info");
        assert_eq!(pf.c(orphan).kind, CellType::Clear);
        assert_eq!(pf.c(orphan).own.obstacle(), INVALID_ID);
        // The crash-fixed pathfinding starts a search off its list.
        assert!(pf.allocate(a));
        pf.start_pathfind(a, None);
        assert!(!pf.info(a).open);
        pf.open_with(a);
        assert!(pf.info(a).open);
        assert_eq!(pf.open_list, Some(a));
    });
}

#[test]
fn a_bridge_attacker_sees_past_three_cells() {
    with_game(|list, ctx| {
        let deck = add_bridge(list, ctx, 2.0, 4.0);
        let attacker = spawn(list, ctx, b"Attacker", [3.0, 55.0, 20.0]);
        set_layer(list, ctx, attacker, deck).unwrap();
        let victim = spawn_cell(list, ctx, b"Victim", [5, 5], 0.0);
        update_objects(list, ctx).unwrap();
        assert_eq!(
            list.pathfinder.cell_on(deck, 0, 5).unwrap().kind,
            CellType::Clear
        );
        assert!(!blocked(list, ctx, attacker, victim));

        // The deck covers the attacker's cell only; the second, third
        // and fourth callbacks are on the ground.
        obstacle(list, ctx, b"Block", [1, 5]);
        assert_eq!(
            list.pathfinder.cell_on(deck, 1, 5).unwrap().kind,
            CellType::Obstacle
        );
        assert!(!blocked(list, ctx, attacker, victim));

        obstacle(list, ctx, b"Block", [2, 5]);
        assert_eq!(
            list.pathfinder.cell_on(deck, 2, 5).unwrap().kind,
            CellType::Obstacle
        );
        assert!(!blocked(list, ctx, attacker, victim));

        // The fourth callback is checked, so an obstacle there blocks.
        obstacle(list, ctx, b"Block", [3, 5]);
        assert_eq!(
            list.pathfinder.cell_on(deck, 3, 5).unwrap().kind,
            CellType::Obstacle
        );
        assert!(blocked(list, ctx, attacker, victim));
    });
}

#[test]
fn a_ground_attacker_to_a_bridge_victim_walks_the_bridge_layer() {
    with_game(|list, ctx| {
        let deck = add_bridge(list, ctx, 2.0, 35.0);
        let attacker = spawn_cell(list, ctx, b"Attacker", [0, 5], 0.0);
        let victim = spawn_cell(list, ctx, b"Victim", [2, 5], 0.0);
        set_layer(list, ctx, victim, deck).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(!blocked(list, ctx, attacker, victim));

        // The ground holds an obstacle, but the bridge's clear cell
        // covers it: the line is the victim's layer's.
        obstacle(list, ctx, b"Block", [1, 5]);
        assert_eq!(list.pathfinder.cell(1, 5).unwrap().kind, CellType::Obstacle);
        assert_eq!(
            list.pathfinder.cell_on(deck, 1, 5).unwrap().kind,
            CellType::Clear
        );
        assert!(!blocked(list, ctx, attacker, victim));
    });
}

#[test]
fn an_off_map_victim_has_no_cell_to_ignore() {
    with_game(|list, ctx| {
        build_map(list, ctx);
        let attacker = spawn_cell(list, ctx, b"Attacker", [1, 5], 0.0);
        // West of the map, so `worldToCell` clips it to cell (0, 5)
        // and says it overflowed.
        let victim = spawn(list, ctx, b"Victim", [-50.0, 55.0, 0.0]);
        update_objects(list, ctx).unwrap();
        assert!(!blocked(list, ctx, attacker, victim));

        // The clipped cell holds an obstacle, but the original's
        // `getCell(layer, &victimPos)` returned no victim cell, so it
        // ignores nothing and the obstacle blocks.
        obstacle(list, ctx, b"Block", [0, 5]);
        assert!(blocked(list, ctx, attacker, victim));
    });
}

#[test]
fn straight_runs_follow_the_originals_mutable_step_test() {
    // `Path::optimize`'s straight-run test keeps the last checked
    // step's difference in dx/dy for the tests after it
    // (`reference/ea-AIPathfind.cpp:540-585`).
    let mut path = Path::default();
    path.prepend_node([20.0, 0.0, 0.0], LAYER_GROUND);
    path.prepend_node([10.0, 0.0, 0.0], LAYER_GROUND);
    path.prepend_node([0.0, 0.0, 0.0], LAYER_GROUND);
    let first = path.first().expect("a first node");
    let last = path.last().expect("a last node");
    assert!(straight_run(&path, first, last), "a horizontal run");

    let mut diagonal = Path::default();
    diagonal.prepend_node([20.0, 20.0, 0.0], LAYER_GROUND);
    diagonal.prepend_node([10.0, 10.0, 0.0], LAYER_GROUND);
    diagonal.prepend_node([0.0, 0.0, 0.0], LAYER_GROUND);
    let first = diagonal.first().expect("a first node");
    let last = diagonal.last().expect("a last node");
    assert!(straight_run(&diagonal, first, last), "a diagonal run");

    let mut bent = Path::default();
    bent.prepend_node([20.0, 10.0, 0.0], LAYER_GROUND);
    bent.prepend_node([10.0, 10.0, 0.0], LAYER_GROUND);
    bent.prepend_node([0.0, 0.0, 0.0], LAYER_GROUND);
    let first = bent.first().expect("a first node");
    let last = bent.last().expect("a last node");
    assert!(!straight_run(&bent, first, last), "a bent run");
}
