// `AIPlayer::queueSupplyTruck`'s choice of harvester template.
//
// `ThingFactory::addTemplate` links each newly loaded template at the head of
// its list, so `ThingFactory::firstTemplate` walks templates newest first.
// The Rust factory stores them in definition order, so the original order is
// this vector from the back: the last HARVESTER defined is tried first.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersNormal = 0
  End
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
  Appearance = FOUR_WHEELS
End
Object Center
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 4
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TruckA
  KindOf = HARVESTER
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 1
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object TruckB
  KindOf = HARVESTER
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 1
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Factory
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
CommandButton Command_TruckA
  Command = UNIT_BUILD
  Object = TruckA
End
CommandButton Command_TruckB
  Command = UNIT_BUILD
  Object = TruckB
End
CommandSet BothTrucks
  1 = Command_TruckA
  2 = Command_TruckB
End
CommandSet OnlyTruckA
  1 = Command_TruckA
End
";

fn build_entry(name: &[u8], location: [f32; 3]) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: true,
        num_rebuilds: 1,
        health: 50,
        ..BuildListInfo::default()
    }
}

/// A three-player game with one initially built supply center on the
/// computer's list and a factory whose command set is `command_set`.
fn with_game<F>(command_set: &[u8], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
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
    sides.sides[2].build_list = vec![build_entry(b"Center", [100.0, 100.0, 0.0])];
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer]
        .default_team
        .expect("a computer team");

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
    let factory_template = data.things.find_index(b"Factory").unwrap();
    let factory = new_object(&mut list, &mut ctx, factory_template, Some(team), 0).unwrap();
    new_map(&mut list, &mut ctx).unwrap();
    list.objects[factory].command_set_override = command_set.to_vec();
    f(&mut list, &mut ctx, computer, factory);
}

fn entry(ctx: &NewObjectContext<'_>, player: usize) -> (i32, i32, ObjectId) {
    let info = ctx.players.players[player]
        .build_list
        .iter()
        .find(|info| info.template_name == b"Center")
        .expect("the supply center");
    (
        info.desired_gatherers,
        info.current_gatherers,
        info.object_id,
    )
}

fn set_entry_current(ctx: &mut NewObjectContext<'_>, player: usize, current: i32) {
    let info = ctx.players.players[player]
        .build_list
        .iter_mut()
        .find(|info| info.template_name == b"Center")
        .expect("the supply center");
    info.current_gatherers = current;
}

/// One AI update with a center like the map built it and then `current`
/// gatherers, a factory able to make both trucks, and units allowed. Returns
/// the queued order, what the temporary unit-building switch was left as,
/// and the center's count afterwards.
fn queue_one_truck(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    current: i32,
) -> (usize, ObjectId, bool, i32) {
    let (desired, initial, _) = entry(ctx, player);
    assert_eq!((desired, initial), (1, -1));
    set_entry_current(ctx, player, current);
    ctx.players.players[player].can_build_units = true;
    ctx.players.players[player].money = 1_000;
    let ai = ctx.players.players[player].ai.as_mut().unwrap();
    ai.team_delay = 0;
    ai.ready_to_build_team = false;
    update_objects(list, ctx).unwrap();
    let ai = ctx.players.players[player].ai.as_ref().unwrap();
    assert_eq!(ai.team_build_queue.len(), 1);
    let queued = &ai.team_build_queue[0];
    assert!(queued.priority_build);
    let order = queued.work_orders[0];
    assert!(order.is_resource_gatherer);
    assert_eq!(order.num_required, 1);
    (
        order.thing,
        order.factory,
        ctx.players.players[player].can_build_units,
        entry(ctx, player).1,
    )
}

#[test]
fn the_newest_harvester_template_is_tried_first_and_binds_a_factory() {
    with_game(b"BothTrucks", |list, ctx, computer, factory| {
        // The INI defines TruckA before TruckB, so the original's list head
        // is TruckB and `firstTemplate` reaches it first.
        let a = ctx.things.find_index(b"TruckA").unwrap();
        let b = ctx.things.find_index(b"TruckB").unwrap();
        assert!(a < b, "templates keep INI definition order");
        let (thing, order_factory, can_build_units, current) =
            queue_one_truck(list, ctx, computer, 0);
        assert_eq!(thing, b);
        assert_eq!(order_factory, list.objects[factory].id);
        assert!(can_build_units);
        assert_eq!(current, 0);
    });
}

#[test]
fn the_next_harvester_template_is_tried_when_the_newest_cannot_be_built() {
    with_game(b"OnlyTruckA", |list, ctx, computer, _factory| {
        let a = ctx.things.find_index(b"TruckA").unwrap();
        let b = ctx.things.find_index(b"TruckB").unwrap();
        assert!(a < b, "templates keep INI definition order");
        let (thing, _, can_build_units, current) = queue_one_truck(list, ctx, computer, 0);
        // TruckB is first in the original's list but its button is absent,
        // so the loop moves on to the next (older) harvester.
        assert_eq!(thing, a);
        assert_ne!(thing, b);
        assert!(can_build_units);
        assert_eq!(current, 0);
    });
}

#[test]
fn the_first_truck_binds_the_factory_and_starts_the_count() {
    with_game(b"BothTrucks", |list, ctx, computer, factory| {
        let b = ctx.things.find_index(b"TruckB").unwrap();
        let (thing, order_factory, can_build_units, current) =
            queue_one_truck(list, ctx, computer, -1);
        assert_eq!(thing, b);
        assert_eq!(order_factory, list.objects[factory].id);
        assert!(can_build_units);
        assert_eq!(current, 0);
    });
}
