//! `StealthUpdate` with `UseRiderStealth` and a first rider without a
//! `StealthUpdate`: the original leaves its local `stealthDelay` unset
//! (`reference/ea-StealthUpdate.cpp:618-634, 875-893`), so the container's own
//! `StealthDelay` and reveal order are taken. A grant still applies to the
//! container, and the rider's missing `CAN_STEALTH` keeps it from stealthing.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::stealth::receive_grant;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Carrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    UseRiderStealth = Yes
    InnateStealth = No
    StealthDelay = 90
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object PlainRider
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
Object Spawner
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 0
    SpawnTemplateName = Slave
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Slave
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    UseRiderStealth = Yes
    InnateStealth = No
    StealthDelay = 90
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[1].default_team;
    new_object(list, ctx, template, team, 0).unwrap()
}

fn is_stealthed(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & status_bit("STEALTHED") != 0
}

fn has_status(list: &ObjectList, object: usize, name: &str) -> bool {
    list.objects[object].status & status_bit(name) != 0
}

fn module_of(list: &ObjectList, object: usize, what: &str) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| match what {
            "stealth" => matches!(m.state, ModuleState::Stealth { .. }),
            "transport" => matches!(m.state, ModuleState::Transport(_)),
            "spawn" => matches!(m.state, ModuleState::Spawn(_)),
            _ => false,
        })
        .unwrap_or_else(|| panic!("a {what} module"))
}

fn contain_rider(list: &mut ObjectList, container: usize, rider: usize) {
    let module = module_of(list, container, "transport");
    match &mut list.objects[container].modules[module].state {
        ModuleState::Transport(contain) => contain.contained.push(rider),
        _ => unreachable!("a transport module"),
    }
    list.objects[rider].contained_by = Some(container);
    list.objects[rider].contained_by_frame = 0;
}

fn stealth_allowed_frame(list: &ObjectList, object: usize) -> u32 {
    let module = module_of(list, object, "stealth");
    match &list.objects[object].modules[module].state {
        ModuleState::Stealth {
            stealth_allowed_frame,
            ..
        } => *stealth_allowed_frame,
        _ => unreachable!("a stealth module"),
    }
}

fn detection_expires_frame(list: &ObjectList, object: usize) -> u32 {
    let module = module_of(list, object, "stealth");
    match &list.objects[object].modules[module].state {
        ModuleState::Stealth {
            detection_expires_frame,
            ..
        } => *detection_expires_frame,
        _ => unreachable!("a stealth module"),
    }
}

#[test]
fn a_rider_without_stealth_keeps_the_containers_delay() {
    with_game(|list, ctx| {
        let carrier = spawn(list, ctx, b"Carrier");
        let rider = spawn(list, ctx, b"PlainRider");
        contain_rider(list, carrier, rider);

        // The constructor starts at the container's delay from frame 0; move
        // past it so only the update's fallback can produce 10 + 3 (90 ms).
        ctx.frame = 10;
        update_objects(list, ctx).expect("a rider without stealth does not stop the update");

        assert!(!is_stealthed(list, carrier));
        assert!(!has_status(list, rider, "CAN_STEALTH"));
        assert_eq!(stealth_allowed_frame(list, carrier), 13);
    });
}

#[test]
fn a_grant_to_a_container_whose_rider_has_no_stealth_uses_its_own_delay() {
    with_game(|list, ctx| {
        let carrier = spawn(list, ctx, b"Carrier");
        let rider = spawn(list, ctx, b"PlainRider");
        contain_rider(list, carrier, rider);
        let module = module_of(list, carrier, "stealth");

        receive_grant(list, ctx, carrier, module, true, 0).expect("the grant is applied");
        assert!(is_stealthed(list, carrier));

        // The first rider owns the container's stealth and lacks
        // `CAN_STEALTH`, so the grant is turned off and the container waits
        // its own delay, not the absent rider's.
        ctx.frame = 10;
        update_objects(list, ctx).expect("the grant's container does not stop the update");
        assert!(!is_stealthed(list, carrier));
        assert_eq!(stealth_allowed_frame(list, carrier), 13);
    });
}

#[test]
fn a_revealed_slave_whose_rider_has_no_stealth_uses_its_own_delay() {
    with_game(|list, ctx| {
        let spawner = spawn(list, ctx, b"Spawner");
        let slave = spawn(list, ctx, b"Slave");
        let rider = spawn(list, ctx, b"PlainRider");
        contain_rider(list, slave, rider);

        let spawn_module = module_of(list, spawner, "spawn");
        let slave_id = list.objects[slave].id;
        match &mut list.objects[spawner].modules[spawn_module].state {
            ModuleState::Spawn(spawn) => spawn.spawn_ids.push(slave_id),
            _ => unreachable!("a spawn module"),
        }

        // The spawner reveals a slave that cannot stealth; the slave's first
        // rider has no `StealthUpdate`, so `markAsDetected` takes the
        // slave's own 90 ms delay (three frames) for its detection.
        for _ in 0..5 {
            update_objects(list, ctx).expect("the reveal does not stop the update");
            if has_status(list, slave, "DETECTED") {
                break;
            }
        }
        let now = ctx.frame.wrapping_sub(1);
        assert!(has_status(list, slave, "DETECTED"));
        assert!(!is_stealthed(list, slave));
        assert_eq!(detection_expires_frame(list, slave), now.wrapping_add(3));
    });
}
