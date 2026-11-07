//! `Path::optimizeGroundPath` at a bridge's entry
//! (`reference/ea-AIPathfind.cpp:602-697`, `Pathfinder::isGroundPathPassable`
//! at `:9669-9681`, `groundPathPassableCallback` at `:9636-9652`).
//!
//! A line that steps from the ground onto a bridge is passable only where
//! every cell on its own layer is as wide as the path; once on the bridge, a
//! clear cell following another cell of its bridge is passable at any width.
//! The optimizer sets its line's layer to the bridge as soon as it crosses
//! the entry, so the cells before and at the transition must still pass the
//! width check on their own layers. Without that, a group path of diameter
//! six straight across a four-cell-wide deck drops the entry node and steers
//! the unit at a deck node while it is still on the ground outside the
//! bridge, which is the KandaharBridge attack-team deadlock.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList, LAYER_GROUND};
use iron_dunes_logic::pathfind::path::Path as SearchPath;
use iron_dunes_logic::pathfind::search::find_ground_path;
use iron_dunes_logic::pathfind::{self, PATHFIND_CELL_SIZE_F};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::sides::SidesList;

/// `PATH_DIAMETER_IN_CELLS`, the diameter `AIGroup` gives a shared ground
/// path (`crates/logic/src/ai/group.rs`).
const PATH_DIAMETER_IN_CELLS: i32 = 6;

/// The ground point in the middle of a pathfinder cell.
fn cell_point(terrain: &Terrain<'_>, cell: [i32; 2]) -> [f32; 3] {
    let x = (cell[0] as f32 + 0.5) * PATHFIND_CELL_SIZE_F;
    let y = (cell[1] as f32 + 0.5) * PATHFIND_CELL_SIZE_F;
    [x, y, terrain.ground_height(x, y)]
}

/// The raw path's first node on a layer above the ground.
fn first_bridge_node(path: &SearchPath) -> usize {
    let mut at = path.first();
    while let Some(node) = at {
        if path.nodes[node].layer != LAYER_GROUND {
            return node;
        }
        at = path.nodes[node].next;
    }
    panic!("the path does not reach the bridge layer");
}

/// Every node on the optimized chain, first to last.
fn optimized_nodes(path: &SearchPath) -> Vec<usize> {
    let mut nodes = Vec::new();
    let mut at = path.first();
    while let Some(node) = at {
        nodes.push(node);
        at = path.nodes[node].next_optimized;
    }
    nodes
}

/// A flat 600 by 400 map whose water strip from x 200 to 350 leaves two
/// ground zones joined only by one bridge along y 205. The deck is four
/// cells wide (`bridge_width` 40), so a group path of diameter six cannot
/// optimize a line through either entry: the entry cell cannot be as wide
/// as the path, and only cells already on the deck may skip that check.
fn with_narrow_bridge<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
End
";
    let mut data = GameData::default();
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
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let triggers = [PolygonTrigger {
        is_water_area: true,
        points: vec![
            [200, -10, 50],
            [350, -10, 50],
            [350, 410, 50],
            [200, 410, 50],
        ],
        ..PolygonTrigger::default()
    }];
    let terrain = Terrain::new(&height_map, &triggers, false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.bridges.push(Bridge::new(
        b"BridgeDeck".to_vec(),
        BridgeInfo {
            from: [190.0, 205.0, 1.0],
            to: [410.0, 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [190.0, 225.0, 1.0],
            from_right: [190.0, 185.0, 1.0],
            to_left: [410.0, 225.0, 1.0],
            to_right: [410.0, 185.0, 1.0],
        },
    ));
    let layer = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = layer;
    assert_ne!(layer, LAYER_GROUND);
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

#[test]
fn the_optimized_ground_path_keeps_a_narrow_bridge_entry() {
    with_narrow_bridge(|list, ctx| {
        let terrain = ctx.terrain.expect("terrain");
        // The approach starts two cells above the deck's row and more than
        // three cells before the entry, so the optimizer crosses the entry
        // while looking for the farthest reachable node at the far end.
        let from = cell_point(terrain, [15, 23]);
        let to = cell_point(terrain, [45, 20]);
        let path = find_ground_path(list, ctx, from, to, PATH_DIAMETER_IN_CELLS, false)
            .unwrap()
            .expect("a ground path across the bridge");

        let entry = first_bridge_node(&path);
        assert!(
            optimized_nodes(&path).contains(&entry),
            "the optimized ground path skipped the bridge entry node {entry}"
        );
    });
}
