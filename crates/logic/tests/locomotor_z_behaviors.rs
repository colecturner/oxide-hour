// `Locomotor::handleBehaviorZ`'s `Z_SEA_LEVEL`,
// `Z_FIXED_SURFACE_RELATIVE_HEIGHT`, `Z_FIXED_ABSOLUTE_HEIGHT` and
// `Z_RELATIVE_TO_GROUND_AND_BUILDINGS`: each places the object directly
// (never with a motive force) and needs calling every frame.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::layer_height;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_layer, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const WIDTH: i32 = 41;
const HEIGHT: i32 = 41;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor SeaLevel
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 10
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 20
  Braking = 20
  Appearance = TWO_LEGS
  ZAxisBehavior = SEA_LEVEL
End
Locomotor FixedAbsolute
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 10
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 20
  Braking = 20
  Appearance = TWO_LEGS
  PreferredHeight = 50
  ZAxisBehavior = FIXED_ABSOLUTE_HEIGHT
End
Locomotor FixedSurface
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 10
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 20
  Braking = 20
  Appearance = TWO_LEGS
  PreferredHeight = 20
  ZAxisBehavior = FIXED_SURFACE_RELATIVE_HEIGHT
End
Locomotor FixedBuildings
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 10
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 20
  Braking = 20
  Appearance = TWO_LEGS
  PreferredHeight = 10
  ZAxisBehavior = FIXED_RELATIVE_TO_GROUND_AND_BUILDINGS
End
Object SeaLevelUnit
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL SeaLevel
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object FixedAbsoluteUnit
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL FixedAbsolute
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object FixedSurfaceUnit
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL FixedSurface
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object FixedBuildingsUnit
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL FixedBuildings
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Tower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 40
End
Object TallDecoy
  KindOf = INERT
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 100
End
";

/// A flat map whose raw height is `raw_height` (a raw unit is 10/16 of a
/// world unit, so a raw height of 8 is z 5), with one water area at z
/// `water_z` over the middle of the map.
fn height_map(raw_height: u8, water_z: Option<i32>) -> (WorldHeightMap, Vec<PolygonTrigger>) {
    let height_map = WorldHeightMap {
        width: WIDTH,
        height: HEIGHT,
        data: vec![raw_height; (WIDTH * HEIGHT) as usize],
        boundaries: vec![(WIDTH - 1, HEIGHT - 1)],
        ..WorldHeightMap::default()
    };
    let triggers = water_z
        .map(|z| {
            vec![PolygonTrigger {
                is_water_area: true,
                points: vec![[100, 100, z], [300, 100, z], [300, 300, z], [100, 300, z]],
                ..PolygonTrigger::default()
            }]
        })
        .unwrap_or_default();
    (height_map, triggers)
}

fn with_game<F>(raw_height: u8, water_z: Option<i32>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    with_world(raw_height, water_z, None, f)
}

fn with_bridge<F>(raw_height: u8, bridge_z: f32, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    with_world(raw_height, None, Some(bridge_z), f)
}

fn with_world<F>(raw_height: u8, water_z: Option<i32>, bridge_z: Option<f32>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    // The height behaviors place the object directly; keep the same
    // frame's physics from moving that height before it is checked.
    data.global_data.gravity = 0.0;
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
    let (height_map, triggers) = height_map(raw_height, water_z);
    let terrain = Terrain::new(&height_map, &triggers, false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    if let Some(z) = bridge_z {
        // A level deck across the middle of the map, above the ground.
        list.bridges.push(Bridge::new(
            b"Deck".to_vec(),
            BridgeInfo {
                from: [100.0, 205.0, z],
                to: [300.0, 205.0, z],
                bridge_width: 40.0,
                from_left: [100.0, 225.0, z],
                from_right: [100.0, 185.0, z],
                to_left: [300.0, 225.0, z],
                to_right: [300.0, 185.0, z],
            },
        ));
        let deck = list.pathfinder.add_bridge(0);
        list.bridges[0].layer = deck;
    }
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    partition::update(list, ctx).unwrap();
    object
}

/// Run the creation frame (a module made in a frame first wakes the next)
/// and then the frame whose AI and physics updates mind the height.
fn run_height_frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// The frame the object's AI should next run. A height behavior that
/// needs constant calling leaves it awake next frame; a `TWO_LEGS`
/// locomotor that does not need it would sleep forever.
fn next_ai_frame(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::Ai(_)))
        .and_then(|m| m.update)
        .expect("an AI update module")
        .next_call_frame()
}

#[test]
fn a_sea_level_unit_sits_on_the_water_then_its_layer() {
    with_game(0, Some(12), |list, ctx| {
        let unit = spawn(list, ctx, b"SeaLevelUnit", [205.0, 205.0, 0.0]);
        assert_eq!(list.objects[unit].position[2], 0.0);
        run_height_frame(list, ctx);
        assert_eq!(list.objects[unit].position[2], 12.0);
        assert_eq!(next_ai_frame(list, unit), 2);

        // Off the water, the same behavior uses the object's layer: the
        // ground here is z 0.
        set_position(list, ctx, unit, [355.0, 205.0, 0.0]).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[unit].position[2], 0.0);
        assert_eq!(next_ai_frame(list, unit), 3);
    });
}

#[test]
fn a_sea_level_unit_off_a_bridge_layer_sits_on_the_ground() {
    with_bridge(16, 20.0, |list, ctx| {
        let deck = list.bridges[0].layer;
        assert_ne!(deck, LAYER_GROUND);
        let unit = spawn(list, ctx, b"SeaLevelUnit", [205.0, 205.0, 20.0]);
        set_layer(list, ctx, unit, deck).unwrap();
        run_height_frame(list, ctx);
        // On the deck, `getLayerHeight` gives the deck's height.
        assert_eq!(list.objects[unit].position, [205.0, 205.0, 20.0]);
        assert_eq!(next_ai_frame(list, unit), 2);

        // Off it, `getLayerHeight`'s clipped default gives the ground's
        // height (raw 16 is z 10), not the deck's wherever a bridge of
        // the layer is.
        set_position(list, ctx, unit, [355.0, 205.0, 20.0]).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[unit].position, [355.0, 205.0, 10.0]);
        assert_eq!(next_ai_frame(list, unit), 3);
    });
}

#[test]
fn a_fixed_absolute_height_unit_is_placed_at_its_preferred_height() {
    with_game(0, None, |list, ctx| {
        let unit = spawn(list, ctx, b"FixedAbsoluteUnit", [205.0, 205.0, 0.0]);
        run_height_frame(list, ctx);
        assert_eq!(list.objects[unit].position, [205.0, 205.0, 50.0]);
        assert_eq!(next_ai_frame(list, unit), 2);
    });
}

#[test]
fn a_fixed_surface_relative_unit_is_placed_over_the_ground() {
    with_game(8, None, |list, ctx| {
        let terrain = ctx.terrain.expect("terrain");
        assert_eq!(terrain.ground_height(205.0, 205.0), 5.0);
        let unit = spawn(list, ctx, b"FixedSurfaceUnit", [205.0, 205.0, 0.0]);
        run_height_frame(list, ctx);
        assert_eq!(list.objects[unit].position, [205.0, 205.0, 25.0]);
        assert_eq!(next_ai_frame(list, unit), 2);
    });
}

#[test]
fn a_fixed_relative_unit_is_placed_over_the_tallest_structure_only() {
    with_game(0, None, |list, ctx| {
        // A taller non-structure must not count: only STRUCTURE objects
        // are measured.
        spawn(list, ctx, b"TallDecoy", [205.0, 205.0, 0.0]);
        spawn(list, ctx, b"Tower", [205.0, 205.0, 0.0]);
        let unit = spawn(list, ctx, b"FixedBuildingsUnit", [205.0, 205.0, 0.0]);
        run_height_frame(list, ctx);
        // The ground is z 0 and the structure's top is 40 above it.
        assert_eq!(list.objects[unit].position, [205.0, 205.0, 50.0]);
        assert_eq!(next_ai_frame(list, unit), 2);
    });
}

#[test]
fn a_bridge_layer_s_height_off_the_bridge_is_the_ground_s() {
    with_bridge(16, 20.0, |list, ctx| {
        let deck = list.bridges[0].layer;
        // On the deck its layer's height is the deck's.
        assert_eq!(layer_height(list, ctx, 205.0, 205.0, deck).unwrap(), 20.0);
        // `getLayerHeight` clips by default (`findBridgeLayerAt` with
        // `isPointOnBridge`), so a point on the layer but off the deck,
        // such as a scattered shot's landing point near a unit on the
        // bridge, is on the ground (raw 16 is z 10).
        assert_eq!(layer_height(list, ctx, 205.0, 260.0, deck).unwrap(), 10.0);
        assert_eq!(layer_height(list, ctx, 355.0, 205.0, deck).unwrap(), 10.0);
    });
}
