//! `ParachuteContain::positionRider` keeps the rider from going below
//! `rider->getHeightAboveTerrain()`, his height above his own layer: a
//! rider over a bridge's layer stops on its deck, not at the ground under
//! it (crafted r7-mountainfox-hard-ffa4 at 8131).
//!
//! Source: `reference/ea-ParachuteContain.cpp:585-604`.

use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_layer, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::parachute::add_to_contain;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Chute
  KindOf = PARACHUTE UNATTACKABLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
Object Rider
  KindOf = INFANTRY
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
End
";

const DECK_Z: f32 = 20.0;

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, u8),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let z = DECK_Z;
    let mut bridge = Bridge::new(
        b"Bridge".to_vec(),
        BridgeInfo {
            from: [100.0, 100.0, z],
            to: [300.0, 100.0, z],
            bridge_width: 40.0,
            from_left: [100.0, 80.0, z],
            from_right: [100.0, 120.0, z],
            to_left: [300.0, 80.0, z],
            to_right: [300.0, 120.0, z],
        },
    );
    bridge.layer = list.pathfinder.add_bridge(0);
    let layer = bridge.layer;
    list.bridges.push(bridge);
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, layer);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn chute_module(list: &ObjectList, chute: usize) -> usize {
    list.objects[chute]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParachuteContain(_)))
        .expect("a parachute module")
}

/// A chute below the deck holding a rider on `layer`: where the rider is
/// put.
fn rider_z(layer_of_rider: impl Fn(u8) -> u8) -> f32 {
    let mut z = 0.0;
    with_game(|list, ctx, bridge| {
        let pos = [200.0, 100.0, DECK_Z - 5.0];
        let chute = spawn(list, ctx, b"Chute", pos);
        let rider = spawn(list, ctx, b"Rider", pos);
        set_layer(list, ctx, rider, layer_of_rider(bridge)).unwrap();
        let module = chute_module(list, chute);
        add_to_contain(list, ctx, chute, module, rider).unwrap();
        assert_eq!(list.objects[rider].contained_by, Some(chute));
        z = list.objects[rider].position[2];
    });
    z
}

#[test]
fn a_rider_on_a_bridge_layer_is_kept_on_its_deck() {
    assert_eq!(rider_z(|bridge| bridge), DECK_Z);
}

#[test]
fn a_rider_on_the_ground_layer_may_hang_below_the_deck() {
    let z = rider_z(|_| LAYER_GROUND);
    assert!(z > 0.0 && z < DECK_Z, "{z}");
}
