// Ported contain stops: whether a container lets its riders fire (a
// `TransportContain` only infantry with `PassengersAllowedToFire`, a
// garrison always unless subdued), a rider leaving a container built on
// `TransportContain` other than a plain transport (an Internet Center), and
// hurting the riders of a container other than a transport (a garrisoned
// battle bus's first death).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::deliver::ai_exit;
use iron_dunes_logic::ai::mood::is_able_to_attack;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::set_disabled;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// A rifleman that can attack, an open and a closed Humvee-like transport,
/// a garrison bunker, a China Internet Center (`InternetHackContain` is a
/// `TransportContain`) and a garrisoned battle bus whose first death hurts
/// its riders by 50%.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Rifleman
  KindOf = INFANTRY CAN_ATTACK
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object OpenTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = Yes
    InitialPayload = Rifleman 1
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object ClosedTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = No
    InitialPayload = Rifleman 1
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = No
    InitialRoster = Rifleman 1
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object InternetCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = InternetHackContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = No
    ExitDelay = 0
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 30
  GeometryHeight = 20
End
Object UndeadGarrison
  KindOf = VEHICLE
  Body = UndeadBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    SecondLifeMaxHealth = 50
  End
  Behavior = BattleBusSlowDeathBehavior ModuleTag_Death
    ThrowForce = 100
    PercentDamageToPassengers = 50%
    EmptyHulkDestructionDelay = 1000
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    InitialRoster = Rifleman 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object UndeadOpenBox
  KindOf = VEHICLE
  Body = UndeadBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    SecondLifeMaxHealth = 50
  End
  Behavior = BattleBusSlowDeathBehavior ModuleTag_Death
    ThrowForce = 100
    PercentDamageToPassengers = 50%
    EmptyHulkDestructionDelay = 1000
  End
  Behavior = OpenContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object UndeadMobBox
  KindOf = VEHICLE
  Body = UndeadBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    SecondLifeMaxHealth = 50
  End
  Behavior = BattleBusSlowDeathBehavior ModuleTag_Death
    ThrowForce = 100
    PercentDamageToPassengers = 50%
    EmptyHulkDestructionDelay = 1000
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[1].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                Some(contain.contained.clone())
            }
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn enter(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, rider: usize, container: usize) {
    step(list, ctx);
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..900 {
        step(list, ctx);
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider never entered");
}

#[test]
fn passengers_fire_from_an_open_transport_a_garrison_and_not_a_closed_one() {
    with_game(|list, ctx| {
        let open = spawn(list, ctx, b"OpenTransport", [100.0, 100.0, 0.0]);
        let closed = spawn(list, ctx, b"ClosedTransport", [150.0, 100.0, 0.0]);
        let bunker = spawn(list, ctx, b"Bunker", [200.0, 100.0, 0.0]);
        for _ in 0..3 {
            step(list, ctx);
        }
        let open_rider = contained(list, open)[0];
        let closed_rider = contained(list, closed)[0];
        let bunker_rider = contained(list, bunker)[0];
        // The open transport and the garrison let their rifleman shoot out;
        // the closed one does not.
        assert!(is_able_to_attack(list, ctx, open_rider).unwrap());
        assert!(!is_able_to_attack(list, ctx, closed_rider).unwrap());
        assert!(is_able_to_attack(list, ctx, bunker_rider).unwrap());
        // `GarrisonContain::isPassengerAllowedToFire` answers FALSE while
        // subdued.
        set_disabled(list, bunker, 10, ctx);
        assert!(!is_able_to_attack(list, ctx, bunker_rider).unwrap());
    });
}

#[test]
fn a_rider_leaves_an_internet_center_by_its_door() {
    with_game(|list, ctx| {
        let center = spawn(list, ctx, b"InternetCenter", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"Rifleman", [100.0, 100.0, 0.0]);
        enter(list, ctx, unit, center);
        assert_eq!(list.objects[unit].contained_by, Some(center));

        let module = ai_module(list, unit);
        ai_exit(list, ctx, unit, module).unwrap();
        for _ in 0..900 {
            step(list, ctx);
            if list.objects[unit].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[unit].contained_by, None);
        assert_eq!(list.objects[unit].contained_by_frame, 0);
    });
}

#[test]
fn destroying_a_rider_removes_it_from_an_internet_center() {
    with_game(|list, ctx| {
        let center = spawn(list, ctx, b"InternetCenter", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"Rifleman", [100.0, 100.0, 0.0]);
        enter(list, ctx, unit, center);
        assert_eq!(list.objects[unit].contained_by, Some(center));

        destroy_object(list, ctx, unit).unwrap();
        assert_eq!(list.objects[unit].contained_by, None);
        assert!(contained(list, center).is_empty());
    });
}

#[test]
fn a_garrisoned_battle_bus_hurts_its_riders_on_its_first_death() {
    with_game(|list, ctx| {
        let bus = spawn(list, ctx, b"UndeadGarrison", [100.0, 100.0, 0.0]);
        for _ in 0..3 {
            step(list, ctx);
        }
        let rider = contained(list, bus)[0];
        assert_eq!(health(&list.objects[rider]), 100.0);

        let blow = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 1000.0,
            kill: false,
            status_type: 0,
        };
        // The bus lives on its second life; its garrisoned rider takes the
        // 50% share of its greatest health.
        attempt_damage(list, ctx, bus, &blow).unwrap();
        assert!(!list.objects[bus].effectively_dead);
        assert_eq!(health(&list.objects[rider]), 50.0);
    });
}

#[test]
fn open_and_mob_nexus_containers_hurt_their_contained_riders() {
    with_game(|list, ctx| {
        for (name, x) in [
            (b"UndeadOpenBox".as_slice(), 100.0),
            (b"UndeadMobBox", 150.0),
        ] {
            let container = spawn(list, ctx, name, [x, 100.0, 0.0]);
            let rider = spawn(list, ctx, b"Rifleman", [x, 105.0, 0.0]);
            // Neither container has its own list state yet; the port finds
            // its riders by their `contained_by`, as a save with one set
            // would.
            list.objects[rider].contained_by = Some(container);
            list.objects[rider].contained_by_frame = ctx.frame;
            assert_eq!(health(&list.objects[rider]), 100.0);

            let blow = DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: None,
                amount: 1000.0,
                kill: false,
                status_type: 0,
            };
            attempt_damage(list, ctx, container, &blow).unwrap();
            assert!(!list.objects[container].effectively_dead);
            assert_eq!(
                health(&list.objects[rider]),
                50.0,
                "{} did not hurt its rider",
                String::from_utf8_lossy(name)
            );
        }
    });
}
