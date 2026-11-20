//! A weapon whose radius damage skips airborne victims
//! (`RadiusDamageAffects = ... NOT_AIRBORNE`) tests each victim with
//! `isSignificantlyAboveTerrain` (`reference/ea-Weapon.cpp`), which
//! measures from the victim's own layer through
//! `Object::calculateHeightAboveTerrain` (`reference/ea-Object.cpp:2775-2781`).
//! A tank on a bridge deck high above the water is therefore not
//! airborne and takes the damage. In 00-31-22 at frame 8446 a small
//! radiation field hurt Battlemaster 1002 on a bridge deck in retail.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, set_layer, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// The deck's height, far above `-(3*3)*gravity` = 9 over the ground
/// height map's water bed.
const DECK: f32 = 40.0;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon GroundFieldWeapon
  AttackRange = 15.0
  PrimaryDamage = 5.0
  PrimaryDamageRadius = 15.0
  DamageType = RADIATION
  DelayBetweenShots = 1000
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS NOT_AIRBORNE
End
Object GroundField
  KindOf = IMMOBILE
  Behavior = FireWeaponUpdate ModuleTag_Fire
    Weapon = GroundFieldWeapon
  End
End
Object Tank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 10.0
End
";

/// A flat 600 by 400 map whose water strip from x 200 to 350 is crossed
/// by a bridge deck 40 high along y 205.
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
            from: [190.0, 205.0, DECK],
            to: [410.0, 205.0, DECK],
            bridge_width: 30.0,
            from_left: [190.0, 220.0, DECK],
            from_right: [190.0, 190.0, DECK],
            to_left: [410.0, 220.0, DECK],
            to_right: [410.0, 190.0, DECK],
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

/// An object standing on the bridge deck at a point.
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
    set_position(list, ctx, object, [at[0], at[1], DECK]).unwrap();
    set_layer(list, ctx, object, layer).unwrap();
    object
}

#[test]
fn not_airborne_radius_damage_hits_a_tank_on_a_bridge_deck() {
    with_bridge(|list, ctx, layer| {
        let tank = spawn_on_deck(list, ctx, b"Tank", layer, [275.0, 205.0]);
        spawn_on_deck(list, ctx, b"GroundField", layer, [280.0, 205.0]);
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[tank].layer, layer);
        for _ in 0..3 {
            ctx.frame += 1;
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(
            body::health(&list.objects[tank]),
            95.0,
            "the tank on the deck counted as airborne"
        );
    });
}
