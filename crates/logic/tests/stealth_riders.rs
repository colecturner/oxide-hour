//! `StealthUpdate`'s rider rules: a container whose passengers may fire
//! stays visible while a rider attacks, a spawner reveals a rider-stealthed
//! slave for its owner's delay, a bike forwards a grant to its rider,
//! and `calcStealthOwner` takes the first contained rider of an ordinary
//! container or of an activated overlord's redirected one.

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
Object Outpost
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    PassengersAllowedToFire = Yes
    Slots = 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    StealthForbiddenConditions = RIDERS_ATTACKING
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object NoFireOutpost
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    PassengersAllowedToFire = No
    Slots = 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    StealthForbiddenConditions = RIDERS_ATTACKING
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object Rifleman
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
    StealthDelay = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
End
Object Rider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = No
    StealthDelay = 3
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bike
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Rider RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_TAXIING
    Slots = 1
    InitialPayload = Rider 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    UseRiderStealth = Yes
    InnateStealth = No
    StealthDelay = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SelfBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    UseRiderStealth = Yes
    InnateStealth = Yes
    StealthDelay = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object GhostRider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    StealthForbiddenConditions = RIDERS_ATTACKING
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Overlord
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 400
    InitialHealth = 400
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    PassengersAllowedToFire = Yes
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    UseRiderStealth = Yes
    InnateStealth = No
    StealthDelay = 0
    StealthForbiddenConditions = RIDERS_ATTACKING
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Portable
  KindOf = STRUCTURE PORTABLE_STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    PassengersAllowedToFire = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 4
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
    // `OBJECT_STATUS_STEALTHED`.
    list.objects[object].status & (1 << 16) != 0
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
            "garrison" => matches!(m.state, ModuleState::Garrison(_)),
            "overlord" => matches!(m.state, ModuleState::Overlord(_)),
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

fn garrison_rider(list: &mut ObjectList, container: usize, rider: usize) {
    let module = module_of(list, container, "garrison");
    match &mut list.objects[container].modules[module].state {
        ModuleState::Garrison(state) => state.contain.contained.push(rider),
        _ => unreachable!("a garrison module"),
    }
    list.objects[rider].contained_by = Some(container);
    list.objects[rider].contained_by_frame = 0;
}

/// An overlord whose first rider is a portable structure redirects its
/// contain list to the structure's.
fn redirect_overlord(list: &mut ObjectList, overlord: usize, rider: usize) {
    let module = module_of(list, overlord, "overlord");
    match &mut list.objects[overlord].modules[module].state {
        ModuleState::Overlord(contain) => {
            contain.contained.push(rider);
            contain.redirection_activated = true;
        }
        _ => unreachable!("an overlord module"),
    }
    list.objects[rider].contained_by = Some(overlord);
    list.objects[rider].contained_by_frame = 0;
}

fn frames_granted(list: &ObjectList, object: usize) -> u32 {
    let module = module_of(list, object, "stealth");
    match &list.objects[object].modules[module].state {
        ModuleState::Stealth { frames_granted, .. } => *frames_granted,
        _ => unreachable!("a stealth module"),
    }
}

#[test]
fn riders_attacking_block_stealth_while_passengers_may_fire() {
    with_game(|list, ctx| {
        let outpost = spawn(list, ctx, b"Outpost");
        let rider = spawn(list, ctx, b"Rifleman");
        contain_rider(list, outpost, rider);
        list.objects[rider].status |= status_bit("IS_ATTACKING");

        // The container lets passengers fire and a rider is attacking, so it
        // may not stealth: the update runs instead of stopping.
        for _ in 0..4 {
            update_objects(list, ctx).unwrap();
            assert!(!is_stealthed(list, outpost));
        }

        // A container that may not fire keeps stealthing even with an
        // attacking rider: `isPassengerAllowedToFire` gates the rule.
        let no_fire = spawn(list, ctx, b"NoFireOutpost");
        let unseen = spawn(list, ctx, b"Rifleman");
        contain_rider(list, no_fire, unseen);
        list.objects[unseen].status |= status_bit("IS_ATTACKING");
        for _ in 0..4 {
            update_objects(list, ctx).unwrap();
        }
        assert!(is_stealthed(list, no_fire));

        // The same setup with a rider that is not attacking does stealth,
        // proving the status above is what kept the first one visible.
        let quiet = spawn(list, ctx, b"Outpost");
        let idler = spawn(list, ctx, b"Rifleman");
        contain_rider(list, quiet, idler);
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(is_stealthed(list, quiet));
        assert!(!is_stealthed(list, outpost));
    });
}

#[test]
fn a_spawner_reveals_a_rider_stealthed_slave_for_its_owners_delay() {
    with_game(|list, ctx| {
        let spawner = spawn(list, ctx, b"Spawner");
        let slave = spawn(list, ctx, b"Slave");
        let rider = spawn(list, ctx, b"Rider");
        contain_rider(list, slave, rider);

        let spawn_module = list.objects[spawner]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)))
            .expect("a spawn module");
        let slave_id = list.objects[slave].id;
        match &mut list.objects[spawner].modules[spawn_module].state {
            ModuleState::Spawn(spawn) => spawn.spawn_ids.push(slave_id),
            _ => unreachable!("a spawn module"),
        }

        // The spawner's own stealth update finds a slave that cannot stealth
        // and calls `markAsDetected`; the slave's rider owns its stealth, so
        // the rider's `StealthDelay` of 3 ms is one frame, not the slave's
        // 1000 ms (30 frames).
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if has_status(list, slave, "DETECTED") {
                break;
            }
        }
        let now = ctx.frame.wrapping_sub(1);
        let module = module_of(list, slave, "stealth");
        let ModuleState::Stealth {
            detection_expires_frame,
            ..
        } = &list.objects[slave].modules[module].state
        else {
            unreachable!("a stealth module");
        };
        assert_eq!(*detection_expires_frame, now.wrapping_add(1));
        assert!(has_status(list, slave, "DETECTED"));
        assert!(!has_status(list, slave, "STEALTHED"));
    });
}

#[test]
fn an_activated_overlords_rider_rules_come_from_its_redirected_container() {
    with_game(|list, ctx| {
        let overlord = spawn(list, ctx, b"Overlord");
        let portable = spawn(list, ctx, b"Portable");
        let rider = spawn(list, ctx, b"GhostRider");
        contain_rider(list, portable, rider);
        redirect_overlord(list, overlord, portable);
        list.objects[rider].status |= status_bit("IS_ATTACKING");

        // `calcStealthOwner` and `isAnyRiderAttacking` both follow the
        // overlord's redirected list: the rider is the owner, and while it
        // attacks the overlord may not stealth.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(!is_stealthed(list, overlord));

        list.objects[rider].status &= !status_bit("IS_ATTACKING");
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(is_stealthed(list, overlord));
    });
}

#[test]
fn a_bike_forwards_a_grant_to_its_rider() {
    with_game(|list, ctx| {
        let bike = spawn(list, ctx, b"Bike");
        // The initial payload makes the rider on the bike's first update.
        let transport = module_of(list, bike, "transport");
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
            let contained = match &list.objects[bike].modules[transport].state {
                ModuleState::Transport(contain) => !contain.contained.is_empty(),
                _ => unreachable!("a transport module"),
            };
            if contained {
                break;
            }
        }
        let rider = match &list.objects[bike].modules[transport].state {
            ModuleState::Transport(contain) => *contain.contained.first().expect("a rider"),
            _ => unreachable!("a transport module"),
        };
        let bike_module = module_of(list, bike, "stealth");
        let granted = status_bit("CAN_STEALTH") | status_bit("STEALTHED");

        iron_dunes_logic::stealth::receive_grant(list, ctx, bike, bike_module, true, 5).unwrap();
        for object in [bike, rider] {
            assert_eq!(list.objects[object].status & granted, granted);
            assert_eq!(frames_granted(list, object), 5);
        }

        iron_dunes_logic::stealth::receive_grant(list, ctx, bike, bike_module, false, 0).unwrap();
        for object in [bike, rider] {
            assert_eq!(list.objects[object].status & granted, 0);
            assert_eq!(frames_granted(list, object), 0);
        }
    });
}

#[test]
fn a_containers_first_rider_is_its_stealth_owner() {
    with_game(|list, ctx| {
        // A garrison is an ordinary container whose rider list is not the
        // transport state. With `UseRiderStealth`, the first contained
        // rider's rules decide: this rider has `CAN_STEALTH` and the bunker
        // itself does not.
        let bunker = spawn(list, ctx, b"Bunker");
        let rider = spawn(list, ctx, b"GhostRider");
        garrison_rider(list, bunker, rider);
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(is_stealthed(list, bunker));

        // With no riders the object is its own owner, so its own innate
        // stealth decides.
        let alone = spawn(list, ctx, b"SelfBunker");
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(is_stealthed(list, alone));
    });
}
