// `Pathfinder::findBrokenBridge`: from and to on ground cells whose
// effective zones differ, a destroyed bridge whose ground-connected entry
// cells lead to both zones names its bridge object. The zones are compared
// as terrain and back through the locomotor set first, so already-joined
// terrain returns none before any bridge is considered.
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
End
Object BridgeDeck
  KindOf = STRUCTURE IMMOBILE BRIDGE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 100.0
  GeometryMinorRadius = 20.0
End
Bridge BridgeDeck
End
";

/// `LocomotorSurfaceType` ground, `SURFACE_TYPE_NAMES[0]`.
const GROUND: u32 = 1 << 0;

/// A 600 by 400 map, all land unless `water` cuts a vertical strip between
/// x 250 and 350. The bridge's ends are at `span` along y 205, a cell above
/// the ground; it is destroyed before the map is classified, so its entry
/// cells keep their ground connection while its deck is impassable.
fn with_game<F>(water: bool, span: [f32; 2], destroyed: bool, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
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
    let mut triggers = Vec::new();
    if water {
        triggers.push(PolygonTrigger {
            is_water_area: true,
            points: vec![
                [250, -10, 50],
                [350, -10, 50],
                [350, 410, 50],
                [250, 410, 50],
            ],
            ..PolygonTrigger::default()
        });
    }
    let terrain = Terrain::new(&height_map, &triggers, false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.bridges.push(Bridge::new(
        b"BridgeDeck".to_vec(),
        BridgeInfo {
            from: [span[0], 205.0, 1.0],
            to: [span[1], 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [span[0], 225.0, 1.0],
            from_right: [span[0], 185.0, 1.0],
            to_left: [span[1], 225.0, 1.0],
            to_right: [span[1], 185.0, 1.0],
        },
    ));
    let deck = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = deck;
    assert_ne!(deck, LAYER_GROUND);
    list.pathfinder.layers[deck as usize].destroyed = destroyed;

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

    // The bridge's damage-system object is made after the map, as in
    // `Bridge::new` the terrain's bridges make it before classification;
    // its id is all this lookup returns.
    let template = ctx.things.find_index(b"BridgeDeck").expect("a deck");
    let bridge = new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    let middle = (span[0] + span[1]) / 2.0;
    set_position(&mut list, &ctx, bridge, [middle, 205.0, 1.0]).unwrap();
    list.bridges[0].object = Some(list.objects[bridge].id);
    f(&mut list, &mut ctx);
}

fn ground_zone(list: &ObjectList, x: i32) -> u16 {
    list.pathfinder.cell(x, 20).expect("a ground cell").zone
}

/// The zone `findBrokenBridge` compares: effective for the ground
/// locomotor, as terrain, then effective again.
fn effective_ground_zone(list: &ObjectList, x: i32) -> u16 {
    let zones = &list.pathfinder.zones;
    let zone = zones.effective_zone(GROUND, false, ground_zone(list, x));
    let zone = zones.effective_terrain_zone(zone);
    zones.effective_zone(GROUND, false, zone)
}

#[test]
fn a_destroyed_bridge_joining_two_ground_zones_returns_its_object() {
    with_game(true, [200.0, 400.0], true, |list, ctx| {
        // The water strip leaves the from and to cells in separate zones.
        assert_ne!(
            effective_ground_zone(list, 5),
            effective_ground_zone(list, 55)
        );
        let bridge = list.bridges[0].object.expect("the bridge's object");
        assert_eq!(
            pathfind::find_broken_bridge(
                list,
                ctx,
                GROUND,
                [50.0, 205.0, 0.0],
                [550.0, 205.0, 0.0],
            )
            .unwrap(),
            Some(bridge)
        );
    });
}

#[test]
fn an_intact_bridge_returns_none() {
    with_game(true, [200.0, 400.0], false, |list, ctx| {
        // The intact layer joins the two sides' zones through its entry
        // cells, so the terrain already connects them.
        assert_eq!(
            effective_ground_zone(list, 5),
            effective_ground_zone(list, 55)
        );
        assert_eq!(
            pathfind::find_broken_bridge(
                list,
                ctx,
                GROUND,
                [50.0, 205.0, 0.0],
                [550.0, 205.0, 0.0],
            )
            .unwrap(),
            None
        );
    });
}

#[test]
fn an_intact_bridge_reaching_one_zone_returns_none() {
    with_game(true, [20.0, 120.0], false, |list, ctx| {
        assert_ne!(
            effective_ground_zone(list, 5),
            effective_ground_zone(list, 55)
        );
        assert_eq!(
            pathfind::find_broken_bridge(
                list,
                ctx,
                GROUND,
                [150.0, 205.0, 0.0],
                [550.0, 205.0, 0.0],
            )
            .unwrap(),
            None
        );
    });
}

#[test]
fn connected_terrain_returns_none_even_with_a_destroyed_bridge() {
    with_game(false, [200.0, 400.0], true, |list, ctx| {
        // The same cells are one zone without the water, so the early
        // `zone1 == zone2` return wins over the layer that could join them.
        assert_eq!(
            effective_ground_zone(list, 5),
            effective_ground_zone(list, 55)
        );
        assert_eq!(
            pathfind::find_broken_bridge(
                list,
                ctx,
                GROUND,
                [50.0, 205.0, 0.0],
                [550.0, 205.0, 0.0],
            )
            .unwrap(),
            None
        );
    });
}

#[test]
fn a_destroyed_bridge_reaching_one_zone_returns_none() {
    with_game(true, [20.0, 120.0], true, |list, ctx| {
        assert_ne!(
            effective_ground_zone(list, 5),
            effective_ground_zone(list, 55)
        );
        // The bridge lies wholly in the from side's zone, so only one of
        // its entry points reaches a zone the other end is not in.
        assert_eq!(
            pathfind::find_broken_bridge(
                list,
                ctx,
                GROUND,
                [150.0, 205.0, 0.0],
                [550.0, 205.0, 0.0],
            )
            .unwrap(),
            None
        );
    });
}
