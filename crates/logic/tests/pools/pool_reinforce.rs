// `doCreateReinforcements`'s `PutInContainer`: the original asks the created
// container, not only a parachute, and leaves an unusable one empty in the
// world before boarding the unit itself.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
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
Object DropPodBad
  KindOf = VEHICLE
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
Object DropChute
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
Object SkyTruckChute
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Deliver
    PutInContainer = DropChute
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

/// Makes the player's team bring two troopers in `transport`, from `Start`
/// to `Rally`, and returns the team, the team name and the two troopers.
fn reinforce(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    transport: &[u8],
) -> (usize, Vec<u8>, Vec<usize>) {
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
        min_units: 2,
        max_units: 2,
        unit_thing_name: b"Trooper".to_vec(),
    }];
    ctx.teams.teams[team].active = false;
    do_create_reinforcements(list, ctx, &name, b"Rally").unwrap();
    let troopers = ctx.things.find_index(b"Trooper").unwrap();
    let troopers = ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .filter(|&m| list.objects[m].template == troopers)
        .collect();
    (team, name, troopers)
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

#[test]
fn a_delivery_puts_its_riders_in_the_modules_own_parachute() {
    with_game(|list, ctx| {
        let (team, _, troopers) = reinforce(list, ctx, b"SkyTruckChute");
        assert_eq!(troopers.len(), 2);
        let drop_chute = ctx.things.find_index(b"DropChute").unwrap();
        let sky_truck = ctx.things.find_index(b"SkyTruckChute").unwrap();
        let truck = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .find(|&m| list.objects[m].template == sky_truck)
            .unwrap();
        let chutes: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == drop_chute)
            .collect();
        assert_eq!(chutes.len(), 2);
        for &trooper in &troopers {
            let chute = list.objects[trooper]
                .contained_by
                .expect("the trooper is in its put-in parachute");
            assert_eq!(list.objects[chute].template, drop_chute);
            assert_eq!(
                list.objects[chute].contained_by,
                Some(truck),
                "the parachute is carried by the transport"
            );
        }
        // The delivery drops each parachute; the trooper stays in it until it
        // lands, so only the chute's own containment is asserted here.
        for _ in 0..600 {
            update_objects(list, ctx).unwrap();
        }
        for &chute in &chutes {
            assert_eq!(
                list.objects[chute].contained_by, None,
                "the put-in parachute is dropped from the transport"
            );
        }
    });
}

#[test]
fn an_unusable_put_in_container_stays_empty_and_the_unit_boards_directly() {
    with_game(|list, ctx| {
        let (team, _, troopers) = reinforce(list, ctx, b"SkyTruckBad");
        let drop_pod = ctx.things.find_index(b"DropPodBad").unwrap();
        let sky_truck = ctx.things.find_index(b"SkyTruckBad").unwrap();
        let truck = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .find(|&m| list.objects[m].template == sky_truck)
            .unwrap();
        for &trooper in &troopers {
            assert_eq!(
                list.objects[trooper].contained_by,
                Some(truck),
                "an invalid container leaves the unit to board by itself"
            );
        }
        let pods: Vec<_> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == drop_pod)
            .collect();
        assert_eq!(pods.len(), 2);
        for &pod in &pods {
            assert_eq!(list.objects[pod].contained_by, None);
            assert!(
                !list
                    .objects
                    .iter()
                    .any(|object| object.contained_by == Some(pod)),
                "the unusable container is left empty"
            );
        }
    });
}
