// `ObjectCreationList`'s `CreateObject` spread formation, `DeliverPayload`'s
// delayed start, and containers other than a parachute in both paths. The
// original is `reference/ea-ObjectCreationList.cpp` (`reallyCreate` lines
// 1387-1404, `DeliverPayloadNugget::create` lines 399-402 and 464-497);
// the search is `reference/ea-PartitionManager.cpp:3698-3730,3887-3961`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Feet
  Surfaces = GROUND
  Speed = 100
  TurnRate = 180
  Acceleration = 100
  Braking = 100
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
ObjectCreationList OCL_Spread
  CreateObject
    ObjectNames = Pebble
    Count = 1
    SpreadFormation = Yes
    MinDistanceAFormation = 20
    MinDistanceBFormation = 20
    MaxDistanceFormation = 30
  End
End
ObjectCreationList OCL_NoSpread
  CreateObject
    ObjectNames = Pebble
    Count = 1
  End
End
ObjectCreationList OCL_Pod
  CreateObject
    ObjectNames = Trooper
    Count = 1
    PutInContainer = DropPod
  End
End
ObjectCreationList OCL_Delayed
  DeliverPayload
    Transport = DelayedTransport
    DelayDeliveryMax = 1000
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    Payload = Trooper 1
  End
End
ObjectCreationList OCL_PodDelivery
  DeliverPayload
    Transport = PodCarrier
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    PutInContainer = DropPod
    Payload = Trooper 1
  End
End
Object SpreadSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_Spread
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object NoSpreadSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_NoSpread
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PodSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_Pod
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DelayedSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_Delayed
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PodDeliverySite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_PodDelivery
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Pebble
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 4
End
Object Trooper
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object DropPod
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    ContainMax = 1
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 12
End
Object DelayedTransport
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object PodCarrier
  KindOf = VEHICLE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 10
    ContainMax = 10
    AllowInsideKindOf = INFANTRY VEHICLE
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(seed: u32, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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

    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(seed);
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

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    position: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn found(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects
        .iter()
        .position(|o| o.template == template && o.id != INVALID_ID)
}

fn made_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    name: &[u8],
    producer: u32,
) -> Vec<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.id != INVALID_ID && o.template == template && o.producer == producer)
        .map(|(index, _)| index)
        .collect()
}

fn run_until_found(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    for _ in 0..20 {
        update_objects(list, ctx).unwrap();
        if let Some(found) = found(list, ctx, name) {
            return found;
        }
    }
    panic!("{} was never made", String::from_utf8_lossy(name));
}

fn contained(list: &ObjectList, object: usize) -> Vec<usize> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                Some(contain.contained.clone())
            }
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn a_spread_formation_uses_the_drawn_first_ring_not_the_creation_point() {
    with_game(1, |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let site = spawn(list, ctx, b"SpreadSite", [100.0, 100.0, 0.0], team);
        let site_id = list.objects[site].id;
        let site_at = list.objects[site].position;
        let pebble = run_until_found(list, ctx, b"Pebble");
        assert_eq!(made_of(list, ctx, b"Pebble", site_id), vec![pebble]);
        let at = list.objects[pebble].position;
        let dx = at[0] - site_at[0];
        let dy = at[1] - site_at[1];
        let distance = (dx * dx + dy * dy).sqrt();
        assert!(
            (distance - 20.0).abs() < 0.01,
            "the first ring is the drawn minimum radius, not the creation point: {distance}"
        );
        assert_eq!(at[2], site_at[2], "the spot is on the highest layer");
    });
}

#[test]
fn without_spread_formation_the_object_stays_at_the_creation_point() {
    with_game(2, |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let site = spawn(list, ctx, b"NoSpreadSite", [150.0, 150.0, 0.0], team);
        let site_id = list.objects[site].id;
        let site_at = list.objects[site].position;
        let pebble = run_until_found(list, ctx, b"Pebble");
        assert_eq!(made_of(list, ctx, b"Pebble", site_id), vec![pebble]);
        assert_eq!(list.objects[pebble].position, site_at);
    });
}

#[test]
fn a_create_object_puts_the_object_in_a_transport_container() {
    with_game(3, |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let site = spawn(list, ctx, b"PodSite", [200.0, 100.0, 0.0], team);
        let site_id = list.objects[site].id;
        let trooper = run_until_found(list, ctx, b"Trooper");
        let pods = made_of(list, ctx, b"DropPod", site_id);
        assert_eq!(pods.len(), 1, "the put-in container was made");
        let pod = pods[0];
        assert!(
            pod < trooper,
            "a CreateObject container is made before what it holds"
        );
        assert_eq!(
            list.objects[trooper].contained_by,
            Some(pod),
            "the shared contain dispatch took the object"
        );
        assert_eq!(contained(list, pod), vec![trooper]);
        assert_eq!(list.objects[pod].producer, site_id);
        assert_eq!(list.objects[trooper].producer, site_id);
    });
}

#[test]
fn a_delivery_puts_the_payload_in_a_transport_container() {
    with_game(4, |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let site = spawn(list, ctx, b"PodDeliverySite", [100.0, 200.0, 0.0], team);
        let site_id = list.objects[site].id;
        let carrier = run_until_found(list, ctx, b"PodCarrier");
        let carrier_id = list.objects[carrier].id;
        assert_eq!(list.objects[carrier].producer, site_id);
        let pods = made_of(list, ctx, b"DropPod", carrier_id);
        let troopers = made_of(list, ctx, b"Trooper", carrier_id);
        assert_eq!(pods.len(), 1, "the put-in container was made");
        assert_eq!(troopers.len(), 1);
        let (pod, trooper) = (pods[0], troopers[0]);
        assert!(
            trooper < pod,
            "a delivery makes the payload before its container"
        );
        assert_eq!(list.objects[trooper].contained_by, Some(pod));
        assert_eq!(contained(list, pod), vec![trooper]);
        assert_eq!(
            list.objects[pod].contained_by,
            Some(carrier),
            "the filled container is carried by the delivery transport"
        );
        assert_eq!(contained(list, carrier), vec![pod]);
    });
}

#[test]
fn a_delayed_delivery_disables_the_transport_from_the_creation_frame() {
    with_game(5, |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        spawn(list, ctx, b"DelayedSite", [100.0, 100.0, 0.0], team);
        // Before the delayed start: the OCL timer starts twice, and the
        // transport's AI module draws four idle offsets entering its state
        // machine in `onObjectCreated` (three attack-move sub-machines, then
        // its own; `reference/ea-AIStates.cpp:690-696`, `:1328`,
        // `:3518-3519`, `:4373-4374`). Each consumes one random word; mirror
        // them with six unit-range draws, then the delayed start's
        // `GameLogicRandomValue(0, DelayDeliveryMax)`.
        *ctx.random = Random::new(5);
        let mut expected = Random::new(5);
        for _ in 0..6 {
            expected.inclusive_i32(1, 1);
        }
        let delay = expected.inclusive_i32(0, 30) as u32;
        let transport = run_until_found(list, ctx, b"DelayedTransport");
        assert_eq!(ctx.random.state(), expected.state());
        let created_frame = ctx.frame - 1;
        let o = &list.objects[transport];
        assert_eq!(
            o.disabled_till_frame[0],
            created_frame + delay,
            "setDisabledUntil(DISABLED_DEFAULT, frame + random(0, max))"
        );
        assert_eq!(
            o.disabled_mask & 1 != 0,
            delay > 0,
            "the disabled bit counts only while the frame is still ahead"
        );
        if delay > 0 {
            let till = o.disabled_till_frame[0];
            while ctx.frame <= till {
                update_objects(list, ctx).unwrap();
            }
            assert_eq!(
                list.objects[transport].disabled_mask & 1,
                0,
                "the disabled status clears at its frame"
            );
        }
    });
}
