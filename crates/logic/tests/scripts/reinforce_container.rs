// `doCreateReinforcements`'s `PutInContainer`: the original makes the
// container, asks `isValidContainerFor` and then the virtual
// `addToContain`, so a non-parachute container holds the member and is
// itself carried by the delivery transport.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::properties::DISABLED_HELD;
use oxide_hour_logic::reinforce::do_create_reinforcements;
use oxide_hour_logic::team::{CreateUnitsInfo, TeamFactory};
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Feet
  Surfaces = GROUND
  Speed = 300
  TurnRate = 180
  Acceleration = 300
  Braking = 300
End
Object Trooper
  KindOf = INFANTRY
  TransportSlotCount = 1
  VisionRange = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object DropPod
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    ContainMax = 1
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 12
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
End
Object DropPodFull
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 0
    ContainMax = 0
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 12
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
End
Object DropPodBad
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    ContainMax = 1
    AllowInsideKindOf = VEHICLE
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 12
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
End
Object DropOverlord
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 12
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
End
Object LargeParachute
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = ParachuteContain ModuleTag_Contain
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 12
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
End
Object SkyTruck
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Deliver
    PutInContainer = DropPod
    DeliveryDistance = 300
    MaxAttempts = 1
    DropDelay = 0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 10
    ContainMax = 10
    AllowInsideKindOf = INFANTRY VEHICLE
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 20
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
End
Object SkyTruckFull
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Deliver
    PutInContainer = DropPodFull
    DeliveryDistance = 300
    MaxAttempts = 1
    DropDelay = 0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 10
    ContainMax = 10
    AllowInsideKindOf = INFANTRY VEHICLE
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 20
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
End
Object SkyTruckBad
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Deliver
    PutInContainer = DropPodBad
    DeliveryDistance = 300
    MaxAttempts = 1
    DropDelay = 0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 10
    ContainMax = 10
    AllowInsideKindOf = INFANTRY VEHICLE
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 20
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
End
Object SkyTruckOverlord
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Deliver
    PutInContainer = DropOverlord
    DeliveryDistance = 300
    MaxAttempts = 1
    DropDelay = 0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 10
    ContainMax = 10
    AllowInsideKindOf = INFANTRY VEHICLE
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 20
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
End
Object SkyTruckOverlordTransport
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Deliver
    PutInContainer = DropOverlord
    DeliveryDistance = 300
    MaxAttempts = 1
    DropDelay = 0
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 10
    AllowInsideKindOf = INFANTRY VEHICLE
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 20
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
End
Object SkyTruckChute
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Deliver
    PutInContainer = LargeParachute
    DeliveryDistance = 300
    MaxAttempts = 1
    DropDelay = 0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 10
    ContainMax = 10
    AllowInsideKindOf = INFANTRY VEHICLE
  End
  Locomotor = SET_NORMAL Feet
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 20
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

/// Makes the player's team bring `members` troopers in `transport` from
/// `Start` to `Rally`, and returns the team, the delivery transport and the
/// troopers.
fn reinforce(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    transport: &[u8],
    members: i32,
) -> (usize, usize, Vec<usize>) {
    let team = ctx.players.players[1].default_team.unwrap();
    let name = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .name
        .clone();
    let proto = ctx.teams.teams[team].prototype;
    let info = &mut ctx.teams.prototypes[proto].template;
    info.team_starts_full = false;
    info.transport_unit_type = transport.to_vec();
    info.start_reinforce_waypoint = b"Start".to_vec();
    info.transports_exit = false;
    info.units_info = vec![CreateUnitsInfo {
        min_units: members,
        max_units: members,
        unit_thing_name: b"Trooper".to_vec(),
    }];
    ctx.teams.teams[team].active = false;
    do_create_reinforcements(list, ctx, &name, b"Rally").unwrap();
    let transport_template = ctx.things.find_index(transport).unwrap();
    let transport = ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .find(|&m| list.objects[m].template == transport_template)
        .expect("the delivery transport");
    let trooper_template = ctx.things.find_index(b"Trooper").unwrap();
    let troopers = ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .filter(|&m| list.objects[m].template == trooper_template)
        .collect();
    (team, transport, troopers)
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let waypoints = [
        Waypoint {
            id: 1,
            name: b"Start".to_vec(),
            location: [100.0, 100.0, 0.0],
            path_labels: Default::default(),
            bi_directional: false,
            links: Vec::new(),
        },
        Waypoint {
            id: 2,
            name: b"Rally".to_vec(),
            location: [100.0, 200.0, 0.0],
            path_labels: Default::default(),
            bi_directional: false,
            links: Vec::new(),
        },
    ];
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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

/// The riders a transport or overlord contain module holds, in order.
fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                Some(contain.contained.clone())
            }
            _ => None,
        })
        .expect("a contain module with a contained list")
}

fn held(list: &ObjectList, object: usize) -> bool {
    list.objects[object].disabled_mask & (1 << DISABLED_HELD) != 0
}

#[test]
fn a_non_parachute_container_holds_the_member_and_rides_the_transport() {
    with_game(|list, ctx| {
        let (team, transport, troopers) = reinforce(list, ctx, b"SkyTruck", 1);
        assert_eq!(troopers.len(), 1);
        let member = troopers[0];
        let pod_template = ctx.things.find_index(b"DropPod").unwrap();
        let pods: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == pod_template)
            .collect();
        assert_eq!(pods.len(), 1, "one container for the accepted member");
        let pod = pods[0];
        assert_eq!(
            list.objects[member].contained_by,
            Some(pod),
            "the member is inside the put-in container"
        );
        assert_eq!(
            list.objects[pod].contained_by,
            Some(transport),
            "the put-in container is carried by the delivery transport"
        );
        assert_eq!(contained(list, pod), vec![member]);
        assert_eq!(contained(list, transport), vec![pod]);
        assert!(held(list, member), "the rider is held");
        assert!(held(list, pod), "the container is held by the transport");
        assert_eq!(
            list.objects[member].position, list.objects[transport].position,
            "the transport's redeploy moves the container, which redeploys its rider"
        );
        assert_eq!(list.objects[pod].position, list.objects[transport].position);
        let filled_at = list.objects[member].sightings.value.location;
        assert_eq!(
            [filled_at[0], filled_at[1]],
            [112.0, 200.0],
            "the rider was deployed at the container's pre-board position"
        );
    });
}

#[test]
fn an_overlord_put_in_container_uses_the_shared_dispatch() {
    with_game(|list, ctx| {
        let (team, transport, troopers) = reinforce(list, ctx, b"SkyTruckOverlord", 1);
        let member = troopers[0];
        let overlord_template = ctx.things.find_index(b"DropOverlord").unwrap();
        let overlords: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == overlord_template)
            .collect();
        assert_eq!(overlords.len(), 1, "one container for the accepted member");
        let overlord = overlords[0];
        assert_eq!(list.objects[member].contained_by, Some(overlord));
        assert_eq!(list.objects[overlord].contained_by, Some(transport));
        assert_eq!(contained(list, overlord), vec![member]);
        assert_eq!(contained(list, transport), vec![overlord]);
        assert!(held(list, member));
        assert!(held(list, overlord));
        // The original's enclosing removal takes the overlord's first rider
        // out of the world with it, though the overlord does not enclose it.
        assert!(list.partition.data[member].is_none());
    });
}

#[test]
fn an_overlord_transport_first_rider_is_not_taken_out_of_the_world() {
    with_game(|list, ctx| {
        let (team, transport, troopers) = reinforce(list, ctx, b"SkyTruckOverlordTransport", 1);
        let member = troopers[0];
        let overlord_template = ctx.things.find_index(b"DropOverlord").unwrap();
        let overlords: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == overlord_template)
            .collect();
        assert_eq!(overlords.len(), 1);
        let overlord = overlords[0];
        assert_eq!(list.objects[member].contained_by, Some(overlord));
        assert_eq!(list.objects[overlord].contained_by, Some(transport));
        assert_eq!(contained(list, overlord), vec![member]);
        assert_eq!(contained(list, transport), vec![overlord]);
        // The transport does not enclose its first rider, so it never
        // recurses into that rider's non-enclosed first rider.
        assert!(
            list.partition.data[overlord].is_some(),
            "the overlord transport's first rider stays in the world"
        );
        assert!(
            list.partition.data[member].is_some(),
            "the first rider of that first rider also stays in the world"
        );
    });
}

#[test]
fn each_accepted_member_gets_only_its_own_container() {
    with_game(|list, ctx| {
        let (team, transport, troopers) = reinforce(list, ctx, b"SkyTruck", 2);
        assert_eq!(troopers.len(), 2);
        let pod_template = ctx.things.find_index(b"DropPod").unwrap();
        let pods: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == pod_template)
            .collect();
        assert_eq!(pods.len(), 2, "one container per member");
        let mut held_pods = Vec::new();
        for &member in &troopers {
            let pod = list.objects[member]
                .contained_by
                .expect("the member is in its put-in container");
            assert_eq!(list.objects[pod].template, pod_template);
            assert_eq!(contained(list, pod), vec![member]);
            assert_eq!(list.objects[pod].contained_by, Some(transport));
            assert!(!held_pods.contains(&pod), "a container is not shared");
            held_pods.push(pod);
        }
        let mut made_order = pods.clone();
        made_order.sort_unstable();
        assert_eq!(
            contained(list, transport),
            made_order,
            "the transport takes the containers in the order they were made"
        );
    });
}

#[test]
fn a_full_container_stays_empty_and_the_member_boards_the_transport() {
    with_game(|list, ctx| {
        let (team, transport, troopers) = reinforce(list, ctx, b"SkyTruckFull", 1);
        let member = troopers[0];
        let pod_template = ctx.things.find_index(b"DropPodFull").unwrap();
        let pods: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == pod_template)
            .collect();
        assert_eq!(pods.len(), 1, "the unusable container is still made");
        let pod = pods[0];
        assert_eq!(
            list.objects[member].contained_by,
            Some(transport),
            "the member boards the transport itself"
        );
        assert_eq!(
            list.objects[pod].contained_by, None,
            "the full container is left outside the transport"
        );
        assert!(contained(list, pod).is_empty());
        assert_eq!(contained(list, transport), vec![member]);
    });
}

#[test]
fn an_invalid_container_stays_empty_and_the_member_boards_the_transport() {
    with_game(|list, ctx| {
        let (team, transport, troopers) = reinforce(list, ctx, b"SkyTruckBad", 1);
        let member = troopers[0];
        let pod_template = ctx.things.find_index(b"DropPodBad").unwrap();
        let pods: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == pod_template)
            .collect();
        assert_eq!(pods.len(), 1, "the unusable container is still made");
        let pod = pods[0];
        assert_eq!(
            list.objects[member].contained_by,
            Some(transport),
            "the member boards the transport itself"
        );
        assert_eq!(
            list.objects[pod].contained_by, None,
            "the invalid container is left outside the transport"
        );
        assert!(contained(list, pod).is_empty());
        assert_eq!(contained(list, transport), vec![member]);
    });
}

#[test]
fn the_parachute_path_still_contains_the_member_first() {
    with_game(|list, ctx| {
        let (team, transport, troopers) = reinforce(list, ctx, b"SkyTruckChute", 1);
        let member = troopers[0];
        let chute_template = ctx.things.find_index(b"LargeParachute").unwrap();
        let chutes: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == chute_template)
            .collect();
        assert_eq!(chutes.len(), 1);
        let chute = chutes[0];
        assert_eq!(
            list.objects[member].contained_by,
            Some(chute),
            "the member is inside its parachute"
        );
        assert_eq!(
            list.objects[chute].contained_by,
            Some(transport),
            "the parachute is carried by the delivery transport"
        );
        assert_eq!(contained(list, transport), vec![chute]);
        assert!(held(list, member));
        assert!(held(list, chute));
    });
}
