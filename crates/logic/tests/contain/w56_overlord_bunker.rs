// `OverlordContain`'s redirected contain: while the China Overlord
// (`ChinaVehicle.ini:337`) carries a portable structure with a contain of
// its own (`ChinaTankOverlordBattleBunker`, `TransportContain` with five
// slots, `ChinaVehicle.ini:757`), every transport query forwards to it
// (`reference/ea-OverlordContain.cpp:181-199`): `isValidContainerFor`
// (`:436-442`), `getContainCount` (`:445-455`), `getContainMax`
// (`:474-480`), `addToContain` (`:293-302`) and `removeFromContain`
// (`:310-321`). The stock bunker is made by `OCL_OverlordBattleBunker`'s
// `ContainInsideSourceObject`, which ends in the same `addToContain` the
// payload below takes.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::mood::is_able_to_attack;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::capture::defect_with_detection;
use oxide_hour_logic::contain::{add_to_transport, order_all_passengers_to_exit};
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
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
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Locomotor Wheels
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 1.0
  ClipSize = 20
  ClipReloadTime = 100
End
Object BattleBunker
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 5
    PassengersAllowedToFire = Yes
    AllowInsideKindOf = INFANTRY
    DamagePercentToUnits = 50%
  End
  Geometry = BOX
  GeometryMajorRadius = 6
  GeometryMinorRadius = 6
  GeometryHeight = 10
End
Object Overlord
  KindOf = VEHICLE TRANSPORT
  TransportSlotCount = 3
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1100
    InitialHealth = 1100
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    DamagePercentToUnits = 100%
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
    PayloadTemplateName = BattleBunker
    ExperienceSinkForRider = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Infantry
  KindOf = INFANTRY CAN_ATTACK
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object OverlordPlain
  KindOf = VEHICLE TRANSPORT
  TransportSlotCount = 3
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1100
    InitialHealth = 1100
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Turret
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 8
End
Object OverlordPilotSeat
  KindOf = VEHICLE TRANSPORT
  TransportSlotCount = 3
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1100
    InitialHealth = 1100
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = PORTABLE_STRUCTURE INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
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
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 30
  GeometryHeight = 20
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mine = players.players[1].default_team.unwrap();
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
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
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
    f(&mut list, &mut ctx, mine);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
    update_objects(list, ctx).unwrap();
}

fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    for module in &list.objects[container].modules {
        if let ModuleState::Transport(contain) | ModuleState::Overlord(contain) = &module.state {
            return contain.contained.clone();
        }
    }
    Vec::new()
}

/// The overlord's redirected contain: the single portable structure it
/// carries.
fn bunker_of(list: &ObjectList, overlord: usize) -> usize {
    let riders = contained(list, overlord);
    assert_eq!(riders.len(), 1, "the overlord carries its battle bunker");
    riders[0]
}

/// Enters `rider` through its AI, as a player's order does, until it is
/// contained by `expected`.
fn enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    rider: usize,
    container: usize,
    expected: usize,
) {
    let module = pathfind::ai_module(list, rider).expect("the rider's AI");
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..600 {
        step(list, ctx);
        if list.objects[rider].contained_by == Some(expected) {
            return;
        }
    }
    panic!(
        "the rider did not enter {expected}; it says {:?}, overlord {:?}, expected {:?}",
        list.objects[rider].contained_by,
        contained(list, container),
        contained(list, expected),
    );
}

#[test]
fn infantry_entering_a_redirecting_overlord_enters_its_battle_bunker() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);
        // `OverlordContain::createPayload` made the portable structure and
        // put it on the overlord, which turned the redirection on.
        let riding = list.objects[overlord]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Overlord(contain) => Some(contain.redirection_activated),
                _ => None,
            })
            .unwrap();
        assert!(riding, "the bunker turned the redirection on");
        assert_eq!(list.objects[bunker].contained_by, Some(overlord));

        let infantry = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, infantry, overlord, bunker);

        // The overlord's own list still holds only the bunker; the ordered
        // unit is inside the bunker (`reference/ea-OverlordContain.cpp:293-302`
        // and `:436-442`).
        assert_eq!(contained(list, overlord), vec![bunker]);
        assert_eq!(contained(list, bunker), vec![infantry]);
    });
}

#[test]
fn a_redirecting_overlord_holds_as_many_as_its_battle_bunker() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);
        // The stock bunker has `Slots = 5` (`ChinaVehicle.ini:758`).
        let mut infantry = Vec::new();
        for _ in 0..5 {
            let made = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
            enter(list, ctx, made, overlord, bunker);
            infantry.push(made);
        }
        assert_eq!(contained(list, bunker), infantry);

        // A sixth does not fit: the capacity is the bunker's, not the
        // overlord's own one-slot list.
        let extra = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        let module = pathfind::ai_module(list, extra).expect("the extra's AI");
        ai_enter(list, ctx, extra, module, overlord, CommandSource::Script).unwrap();
        for _ in 0..600 {
            step(list, ctx);
        }
        assert_eq!(list.objects[extra].contained_by, None);
        assert_eq!(contained(list, bunker), infantry);
    });
}

#[test]
fn a_battle_bunker_passenger_fires_out_of_a_redirecting_overlord() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);
        let infantry = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, infantry, overlord, bunker);

        // Both the stock Overlord and its BattleBunker set
        // `PassengersAllowedToFire = Yes` (`ChinaVehicle.ini:341` and
        // `:759`); the bunker's `TransportContain` asks the overlord it
        // rides on, which forwards nothing (`reference/ea-TransportContain.cpp:594-625`).
        assert!(is_able_to_attack(list, ctx, infantry).unwrap());
    });
}

#[test]
fn a_battle_bunker_passenger_leaves_when_the_overlord_dies() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);
        let infantry = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, infantry, overlord, bunker);
        assert_eq!(health(&list.objects[infantry]), 100.0);

        let blow = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 2000.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, overlord, &blow).unwrap();
        for _ in 0..5 {
            step(list, ctx);
        }

        assert!(list.objects[overlord].effectively_dead);
        // `OverlordContain::onDie` kills the rider (the bunker) first
        // (`reference/ea-OverlordContain.cpp:205-227`). The bunker's own
        // `TransportContain::onDie` then takes its share of the riders'
        // health (`DamagePercentToUnits = 50%`) and puts back in the world
        // those free to exit.
        assert!(list.objects[bunker].effectively_dead);
        assert_eq!(list.objects[infantry].contained_by, None);
        assert!(!list.objects[infantry].effectively_dead);
        assert_eq!(health(&list.objects[infantry]), 50.0);
    });
}

/// `teamStartsFull` loads a team's members into the transports on it through
/// `getContainMax` and `addToContain` (`reference/ea-ScriptActions.cpp:606-654`),
/// which on a redirecting overlord answer for its bunker. The fixture gives
/// the overlord `KINDOF_TRANSPORT` so the branch considers it, as the stock
/// Object INIs do not.
#[test]
fn team_starts_full_reinforcement_loads_into_the_battle_bunker() {
    with_game(|list, ctx, _mine| {
        let team = ctx.players.players[1].default_team.unwrap();
        let name = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
            .name
            .clone();
        let proto = ctx.teams.teams[team].prototype;
        let info = &mut ctx.teams.prototypes[proto].template;
        info.team_starts_full = true;
        info.transport_unit_type = b"Overlord".to_vec();
        info.start_reinforce_waypoint = b"Start".to_vec();
        info.transports_exit = false;
        info.units_info = vec![CreateUnitsInfo {
            min_units: 5,
            max_units: 5,
            unit_thing_name: b"Infantry".to_vec(),
        }];
        ctx.teams.teams[team].active = false;
        do_create_reinforcements(list, ctx, &name, b"Rally").unwrap();

        let overlord_template = ctx.things.find_index(b"Overlord").unwrap();
        let overlord = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .find(|&m| list.objects[m].template == overlord_template)
            .expect("the delivery overlord");
        let bunker = bunker_of(list, overlord);
        let infantry_template = ctx.things.find_index(b"Infantry").unwrap();
        let infantry: Vec<usize> = ctx.teams.teams[team]
            .members
            .iter()
            .copied()
            .filter(|&m| list.objects[m].template == infantry_template)
            .collect();
        assert_eq!(infantry.len(), 5);
        assert_eq!(contained(list, overlord), vec![bunker]);
        assert_eq!(contained(list, bunker), infantry);
        for unit in infantry {
            assert_eq!(list.objects[unit].contained_by, Some(bunker));
        }
    });
}

fn ai_machine_state(list: &ObjectList, object: usize) -> &AiStateId {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(state) => state.machine.as_ref().map(|machine| &machine.state),
            _ => None,
        })
        .expect("an AI machine")
}

#[test]
fn exiting_all_passengers_forwards_to_the_battle_bunkers_riders() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);
        let first = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, first, overlord, bunker);
        let second = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, second, overlord, bunker);
        assert_eq!(contained(list, bunker), [first, second]);

        // `getContainedItemsList` forwards while redirecting
        // (`reference/ea-OverlordContain.cpp:484-491`), so the order names
        // the bunker's passengers, not the bunker.
        order_all_passengers_to_exit(list, ctx, overlord, true).unwrap();

        assert_eq!(list.objects[first].contained_by, None);
        assert_eq!(list.objects[second].contained_by, None);
        assert!(contained(list, bunker).is_empty());
        assert_eq!(contained(list, overlord), vec![bunker]);
        assert_eq!(list.objects[bunker].contained_by, Some(overlord));
    });
}

#[test]
fn destroying_a_redirecting_overlord_releases_the_bunkers_passengers() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);
        let passenger = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, passenger, overlord, bunker);

        // `OverlordContain::onDelete` empties the rider's contain through
        // the rider, then its own list
        // (`reference/ea-OverlordContain.cpp:232-248`).
        destroy_object(list, ctx, overlord).unwrap();

        assert!(contained(list, overlord).is_empty());
        assert!(contained(list, bunker).is_empty());
        assert_eq!(list.objects[bunker].contained_by, None);
        assert_eq!(list.objects[passenger].contained_by, None);
        assert!(!list.objects[bunker].effectively_dead);
        assert!(!list.objects[passenger].effectively_dead);
    });
}

#[test]
fn destroying_the_battle_bunker_detaches_it_from_the_overlord() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);

        // `Object::onDestroy` forwards `removeFromContain`, which would not
        // remove the host rider itself; the destroy caller removes it from
        // the Overlord's own list.
        destroy_object(list, ctx, bunker).unwrap();

        assert!(contained(list, overlord).is_empty());
        assert_eq!(list.objects[bunker].contained_by, None);
    });
}

#[test]
fn defecting_a_redirecting_overlord_keeps_the_bunker_and_ejects_its_passengers() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"Overlord", mine, [100.0, 100.0, 0.0]);
        let bunker = bunker_of(list, overlord);
        let passenger = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, passenger, overlord, bunker);
        let new_team = ctx.players.players[0].default_team.unwrap();

        // `OverlordContain::isKickOutOnCapture` forwards to the bunker,
        // whose `TransportContain` says yes; `removeAllContained` forwards
        // to the bunker's passengers, keeping the bunker itself.
        defect_with_detection(list, ctx, overlord, new_team, 0).unwrap();

        assert_eq!(contained(list, overlord), vec![bunker]);
        assert_eq!(list.objects[bunker].contained_by, Some(overlord));
        assert_eq!(list.objects[passenger].contained_by, None);
    });
}

#[test]
fn defecting_an_overlord_with_a_plain_turret_keeps_the_turret() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"OverlordPlain", mine, [100.0, 100.0, 0.0]);
        let turret = spawn(list, ctx, b"Turret", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, turret, overlord, overlord);
        let new_team = ctx.players.players[0].default_team.unwrap();

        // `getRedirectedContain` is null: the portable structure has no
        // contain, so `isKickOutOnCapture` says no and keeps it.
        defect_with_detection(list, ctx, overlord, new_team, 0).unwrap();

        assert_eq!(contained(list, overlord), vec![turret]);
        assert_eq!(list.objects[turret].contained_by, Some(overlord));
    });
}

/// `OpenContain::removeFromContainViaIterator` erases the rider before it
/// asks `isEnclosingContainerFor` (`reference/ea-OpenContain.cpp:643-662`),
/// and an Overlord encloses all but its first rider
/// (`reference/ea-OverlordContain.cpp:494-504`). When the overlord dies with
/// a plain turret first and an infantry second, the turret leaves first, so
/// the infantry is no longer behind it but is the only rider, enclosed, and
/// comes back into the partition (sw12craft x5-oasis-2v2: a ShockWave
/// Paladin's pilot, burned to death, collides with the `FlamingInfantry` it
/// becomes in 18891).
#[test]
fn an_overlords_second_rider_returns_to_the_partition_when_it_dies() {
    with_game(|list, ctx, mine| {
        let overlord = spawn(list, ctx, b"OverlordPilotSeat", mine, [100.0, 100.0, 0.0]);
        let turret = spawn(list, ctx, b"Turret", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, turret, overlord, overlord);
        let infantry = spawn(list, ctx, b"Infantry", mine, [110.0, 100.0, 0.0]);
        enter(list, ctx, infantry, overlord, overlord);
        assert_eq!(contained(list, overlord), vec![turret, infantry]);
        let registered = |list: &ObjectList, o: usize| list.partition.data[o].is_some();
        // The turret, first, is not enclosed and stays in the world.
        assert!(registered(list, turret));
        assert!(!registered(list, infantry));

        let blow = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 2000.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, overlord, &blow).unwrap();

        assert!(list.objects[overlord].effectively_dead);
        assert_eq!(list.objects[infantry].contained_by, None);
        assert_eq!(list.objects[turret].contained_by, None);
        assert!(registered(list, infantry));
        assert!(registered(list, turret));
    });
}

#[test]
fn a_delivery_into_an_internet_center_hacks_with_any_ai_rider() {
    with_game(|list, ctx, mine| {
        let center = spawn(list, ctx, b"InternetCenter", mine, [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"Infantry", mine, [90.0, 100.0, 0.0]);
        let module = pathfind::ai_module(list, unit).expect("the unit's AI");
        ai_enter(list, ctx, unit, module, center, CommandSource::Script).unwrap();
        // An ordinary AI rider has no `HackInternetAIUpdate`; entering an
        // Internet Center still runs `privateHackInternet`, which clears
        // the machine before its failed `findUpdateModule`
        // (`reference/ea-AIUpdate.cpp:4144-4162`).
        assert!(matches!(ai_machine_state(list, unit), AiStateId::Enter(_)));

        // The delivery's `addToContain` must dispatch by the real contain
        // kind (`InternetHackContain::onContaining`,
        // `reference/ea-InternetHackContain.cpp:85-90`).
        add_to_transport(list, ctx, center, unit).unwrap();

        assert_eq!(list.objects[unit].contained_by, Some(center));
        assert!(
            matches!(ai_machine_state(list, unit), AiStateId::Idle),
            "the auto-hack clears any AI rider's machine"
        );
    });
}
