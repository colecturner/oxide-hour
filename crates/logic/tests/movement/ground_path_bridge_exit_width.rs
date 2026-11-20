//! `Pathfinder::findGroundPath` measures a neighbour's width on the
//! neighbour's own layer: `clearCellForDiameter(crusher, x, y,
//! newCell->getLayer(), pathDiameter)`
//! (`reference/community-AIPathfind.cpp:3496`,
//! `reference/ea-AIPathfind.cpp:7232`). A step from a bridge's layer to a
//! ground cell beyond the deck's footprint reads the ground's cells around
//! it, those under the deck included, not the deck's. In 00-31-22 a group
//! ground path left a bridge at another cell, which moved the corner normals
//! of the column paths and Gattling Tank 1345's goals.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList, LAYER_GROUND};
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

/// A flat 600 by 400 map whose water strip from x 200 to 350 leaves two
/// ground zones joined only by one bridge along y 205. The deck is eight
/// cells wide (`bridge_width` 80), its outer rows rails. The ground under
/// the deck is bridge-impassable except at the entry column x 18, so a step
/// off the entry reads other cells on the ground than on the deck.
fn with_wide_bridge<F>(f: F)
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
            bridge_width: 80.0,
            from_left: [190.0, 245.0, 1.0],
            from_right: [190.0, 165.0, 1.0],
            to_left: [410.0, 245.0, 1.0],
            to_right: [410.0, 165.0, 1.0],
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
fn a_step_off_a_bridge_reads_the_grounds_width() {
    with_wide_bridge(|list, ctx| {
        let terrain = ctx.terrain.expect("terrain");
        let mut from = cell_point(terrain, [30, 20]);
        from[2] = 1.0;
        let to = cell_point(terrain, [5, 35]);
        let path = find_ground_path(list, ctx, from, to, PATH_DIAMETER_IN_CELLS, false)
            .unwrap()
            .expect("a ground path across the bridge");
        let mut cells = Vec::new();
        let mut at = path.first();
        while let Some(node) = at {
            let p = path.nodes[node].position;
            let cell = [
                (p[0] / PATHFIND_CELL_SIZE_F) as i32,
                (p[1] / PATHFIND_CELL_SIZE_F) as i32,
            ];
            cells.push((cell, path.nodes[node].layer));
            at = path.nodes[node].next;
        }
        let exit = cells
            .iter()
            .position(|&(_, layer)| layer == LAYER_GROUND)
            .expect("the path reaches the ground");
        // Each cell beside the entry reads the bridge-impassable ground
        // under the deck's next column, so a straight step off and a
        // diagonal one pay the same width penalty, and the path turns for
        // the goal at once. Read on the deck, the cells beside the middle
        // rows were wide, and the path stepped straight off to (17, 21).
        assert_eq!(cells[exit - 1], ([18, 21], list.bridges[0].layer));
        assert_eq!(cells[exit], ([17, 22], LAYER_GROUND));
    });
}
