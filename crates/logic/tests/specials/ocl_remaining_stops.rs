// `ObjectCreationList`'s remaining stops: a delivered payload's and its
// container's special power tracking, `ContainInsideSourceObject`, and
// `DiesOnBadLand` of an object on a bridge's layer. The original is
// `reference/ea-ObjectCreationList.cpp` (`DeliverPayloadNugget::create`
// lines 464-497, `doStuffToObj` lines 1246-1269 and 1295-1325).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DEATH_NAMES;
use oxide_hour_data::roads::{TerrainRoadType, TerrainRoads};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine;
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
SpecialPower SuperweaponTest
  ReloadTime = 3000
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 30
  Braking = 30
  TurnRate = 90
End
ObjectCreationList OCL_PayloadDieDelivery
  DeliverPayload
    Transport = PlainTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    Payload = PayloadWithDie 2
  End
End
ObjectCreationList OCL_ChuteDieDelivery
  DeliverPayload
    Transport = PlainTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    PutInContainer = ChuteWithDie
    Payload = DeliveryPayload 1
  End
End
ObjectCreationList OCL_ContainInside
  CreateObject
    ObjectNames = Containable
    Count = 1
    ContainInsideSourceObject = Yes
  End
End
ObjectCreationList OCL_BridgeBadLand
  CreateObject
    ObjectNames = Pebble
    Count = 1
    Disposition = ON_GROUND_ALIGNED
    DiesOnBadLand = Yes
  End
End
Object PayloadDieSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_PayloadDieDelivery
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ChuteDieSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_ChuteDieDelivery
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ContainSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_ContainInside
    MinDelay = 1
    MaxDelay = 1
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object WrongContainSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_ContainInside
    MinDelay = 1
    MaxDelay = 1
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = STRUCTURE
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object BridgeSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_BridgeBadLand
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PlainTransport
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object DeliveryPayload
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object PayloadWithDie
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object ChuteWithDie
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
Object Containable
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object Pebble
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
";

/// The neutral player and `Player_1`, whose scripts run. A terrain and the
/// bridges already in `bridges` are put in place before its pathfinder map
/// is made, as a map load does.
fn with_game<F>(
    scripts: Option<oxide_hour_map::script::ScriptList>,
    terrain: Option<&Terrain<'_>>,
    bridges: Vec<Bridge>,
    f: F,
) where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 1000.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", true)] {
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
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, terrain);
    list.bridges = bridges;
    for bridge in 0..list.bridges.len() {
        let layer = list.pathfinder.add_bridge(bridge);
        list.bridges[bridge].layer = layer;
    }
    let mut random = Random::new(1);
    if let Some(scripts) = &scripts {
        list.scripts = Some(script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &[None, Some(scripts)],
        ));
    }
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
        terrain,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn all_of(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Vec<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.id != INVALID_ID && o.template == template)
        .map(|(index, _)| index)
        .collect()
}

fn made_by(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    name: &[u8],
    producer: u32,
) -> Vec<usize> {
    all_of(list, ctx, name)
        .into_iter()
        .filter(|&index| list.objects[index].producer == producer)
        .collect()
}

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|name| *name == death)
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

fn notes(list: &ObjectList) -> &[(usize, Vec<u8>, u32)] {
    &list
        .scripts
        .as_ref()
        .expect("the script engine")
        .finished_special_powers
}

#[test]
fn a_delivered_payload_notes_the_power_only_for_the_first_of_its_count() {
    with_game(Some(Default::default()), None, Vec::new(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let primary = spawn(list, ctx, b"PayloadDieSite", [0.0, 0.0, 0.0], team);
        let primary_id = list.objects[primary].id;
        let payloads = (0..5)
            .find_map(|_| {
                update_objects(list, ctx).unwrap();
                let found = all_of(list, ctx, b"PayloadWithDie");
                (!found.is_empty()).then_some(found)
            })
            .expect("the delivery ran");
        assert_eq!(payloads.len(), 2, "the whole payload count was made");
        let first = payloads[0];
        let second = payloads[1];
        attempt_damage(list, ctx, first, &lethal("NORMAL")).unwrap();
        assert_eq!(
            notes(list),
            [(1, b"SuperweaponTest".to_vec(), primary_id)],
            "the first payload's die creator is the primary"
        );
        attempt_damage(list, ctx, second, &lethal("NORMAL")).unwrap();
        assert_eq!(
            notes(list).len(),
            1,
            "the second payload's creator is INVALID_ID, so its death notes nothing"
        );
    });
}

#[test]
fn a_delivered_container_notes_the_power_from_the_primary() {
    with_game(Some(Default::default()), None, Vec::new(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let primary = spawn(list, ctx, b"ChuteDieSite", [0.0, 0.0, 0.0], team);
        let primary_id = list.objects[primary].id;
        let containers = (0..5)
            .find_map(|_| {
                update_objects(list, ctx).unwrap();
                let found = all_of(list, ctx, b"ChuteWithDie");
                (!found.is_empty()).then_some(found)
            })
            .expect("the delivery ran");
        assert_eq!(containers.len(), 1, "the delivery container was made");
        attempt_damage(list, ctx, containers[0], &lethal("NORMAL")).unwrap();
        assert_eq!(
            notes(list),
            [(1, b"SuperweaponTest".to_vec(), primary_id)],
            "the container's die creator is the primary"
        );
    });
}

#[test]
fn contain_inside_source_contains_what_it_can_and_destroys_the_rest() {
    with_game(None, None, Vec::new(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let source = spawn(list, ctx, b"ContainSite", [40.0, 40.0, 0.0], team);
        let source_id = list.objects[source].id;
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let contained = made_by(list, ctx, b"Containable", source_id);
        assert_eq!(contained.len(), 1, "the object was made");
        assert_eq!(
            list.objects[contained[0]].contained_by,
            Some(source),
            "the created object is inside its source"
        );

        // A contain module that refuses the object stillborns it.
        let wrong = spawn(list, ctx, b"WrongContainSite", [80.0, 80.0, 0.0], team);
        let wrong_id = list.objects[wrong].id;
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let refused = made_by(list, ctx, b"Containable", wrong_id);
        assert!(
            refused.is_empty(),
            "an object that cannot be contained is destroyed, not left in the world"
        );
    });
}

/// A 61 by 61 map whose ground is all under water, with a bridge from
/// `[100, 300]` to `[200, 300]`.
fn bridge_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let triggers = [PolygonTrigger {
        is_water_area: true,
        points: vec![
            [-10, -10, 50],
            [1000, -10, 50],
            [1000, 1000, 50],
            [-10, 1000, 50],
        ],
        ..PolygonTrigger::default()
    }];
    let roads = TerrainRoads {
        bridges: vec![TerrainRoadType {
            name: b"BridgeDeck".to_vec(),
            is_bridge: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut terrain = Terrain::new(&height_map, &triggers, false);
    terrain.roads = Some(&roads);
    let bridge = Bridge::new(
        b"BridgeDeck".to_vec(),
        BridgeInfo {
            from: [100.0, 300.0, 2.0],
            to: [200.0, 300.0, 2.0],
            bridge_width: 40.0,
            from_left: [100.0, 320.0, 2.0],
            from_right: [100.0, 280.0, 2.0],
            to_left: [200.0, 320.0, 2.0],
            to_right: [200.0, 280.0, 2.0],
        },
    );
    with_game(None, Some(&terrain), vec![bridge], f);
}

#[test]
fn dies_on_bad_land_reads_the_objects_layer_cell() {
    bridge_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let layer = list.bridges[0].layer;
        assert_ne!(layer, oxide_hour_logic::object::LAYER_GROUND);
        // On the deck, the bridge's clear cell keeps it alive even though
        // the ground under it is water. The bridge layer used to be an
        // explicit unsupported stop.
        let source = spawn(list, ctx, b"BridgeSite", [150.0, 300.0, 2.0], team);
        let source_id = list.objects[source].id;
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let alive = made_by(list, ctx, b"Pebble", source_id);
        assert_eq!(alive.len(), 1, "the object on the deck was made");
        assert_eq!(
            list.objects[alive[0]].layer, layer,
            "the created object landed on the bridge's layer"
        );
        assert!(
            !list.objects[alive[0]].effectively_dead,
            "the bridge's clear cell is not bad land"
        );
    });
}
