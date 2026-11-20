//! `Pathfinder::moveAllies` reads each path node's cells on that node's
//! own layer (`getCell(node->getLayer(), i, j)`,
//! `reference/ea-AIPathfind.cpp:10143`). On a bridge deck an ally
//! standing on the path is marked on the bridge layer's cells, not the
//! ground's, so it is told to move out of the way there as anywhere else.
//! In 00-31-22 at frame 7312 Battlemaster 976's attack path on a bridge
//! moved the idle Battlemaster 999 aside in retail.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_move_to_position;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_layer, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::pathfind::{self, ai_module};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Treads
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  MinSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Tank
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  KindOf = VEHICLE
  Locomotor = SET_NORMAL Treads
  Geometry = CYLINDER
  GeometryMajorRadius = 15.0
  GeometryHeight = 10.0
End
Object Builder
  Behavior = DozerAIUpdate ModuleTag_AI
  End
  KindOf = VEHICLE DOZER
  Locomotor = SET_NORMAL Treads
  Geometry = CYLINDER
  GeometryMajorRadius = 15.0
  GeometryHeight = 10.0
End
";

/// A flat 600 by 400 map whose water strip from x 200 to 350 is crossed
/// only by a bridge along y 205, three cells wide, which a unit standing
/// on the deck fills.
fn with_bridge<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, u8),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
            bridge_width: 30.0,
            from_left: [190.0, 220.0, 1.0],
            from_right: [190.0, 190.0, 1.0],
            to_left: [410.0, 220.0, 1.0],
            to_right: [410.0, 190.0, 1.0],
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
    f(&mut list, &mut ctx, layer);
}

/// A unit standing on the bridge deck at a point.
fn spawn_on_deck(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    layer: u8,
    at: [f32; 2],
) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let team = ctx.players.players[1].default_team.unwrap();
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, [at[0], at[1], 1.0]).unwrap();
    set_layer(list, ctx, object, layer).unwrap();
    object
}

fn is_moving_out_of_the_way(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object).unwrap();
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.machine.as_ref().is_some_and(|m| m.temporary.is_some()) && ai.path.is_some()
}

#[test]
fn a_path_on_a_bridge_moves_an_ally_standing_on_the_deck_out_of_the_way() {
    with_bridge(|list, ctx, layer| {
        let dozer = spawn_on_deck(list, ctx, b"Builder", layer, [235.0, 205.0]);
        let tank = spawn_on_deck(list, ctx, b"Tank", layer, [275.0, 205.0]);
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[tank].layer, layer);
        assert!(!is_moving_out_of_the_way(list, tank));

        // A dozer always clears its path; its route along the deck runs
        // through the tank's cells, which are marked on the bridge layer.
        let module = ai_module(list, dozer).unwrap();
        ai_move_to_position(
            list,
            ctx,
            dozer,
            module,
            [315.0, 205.0, 1.0],
            CommandSource::Player,
        )
        .unwrap();
        for _ in 0..3 {
            ctx.frame += 1;
            update_objects(list, ctx).unwrap();
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            if is_moving_out_of_the_way(list, tank) {
                break;
            }
        }
        assert!(
            is_moving_out_of_the_way(list, tank),
            "the tank on the deck was not told to move out of the way"
        );
    });
}
