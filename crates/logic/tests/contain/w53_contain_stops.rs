// The stock-reachable contain stops ported for wave-053:
//
// * `OpenContain::addOrRemoveObjFromWorld` (`reference/ea-OpenContain.cpp:
//   230-276`) removes a contained rider leaving the world, and then each
//   contained object the container does *not* enclose; an overlord's
//   portable structure rides on top, a parachute's rider does not, and a
//   bike's rider is enclosed. Stock reach: a China Overlord or a GLA
//   Combat Bike driving into a Tunnel Network (`TunnelContain` accepts
//   every non-aircraft unit).
// * The post-ship Jarmen Kell fix in `TransportContain::onContaining`
//   and `onRemoving` (`reference/ea-TransportContain.cpp:312-324` and
//   `:426-438`): a combat bike (`CLIFF_JUMPER`) and the hero salvager it
//   carries transfer the secondary weapon's next-shot stats in both
//   directions. Stock reach: Jarmen Kell riding a GLA Combat Bike.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::contain::order_all_passengers_to_exit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::{fire_weapon_at_object, WeaponStatus};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
Weapon BikeGun
  AttackRange = 100.0
  PrimaryDamage = 1.0
  ClipSize = 20
  ClipReloadTime = 100
End
Weapon BikeSniper
  AttackRange = 100.0
  PrimaryDamage = 1.0
  ClipSize = 1
  ClipReloadTime = 5000
End
Weapon HeroRifle
  AttackRange = 100.0
  PrimaryDamage = 1.0
  ClipSize = 20
  ClipReloadTime = 100
End
Weapon HeroSniper
  AttackRange = 100.0
  PrimaryDamage = 1.0
  ClipSize = 1
  ClipReloadTime = 5000
End
Object Tunnel
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object Turret
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
End
Object Overlord
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PayloadTemplateName = Turret
    PassengersInTurret = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Carrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = VEHICLE
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 14
  GeometryHeight = 6
End
Object Bike
  KindOf = VEHICLE CLIFF_JUMPER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Hero RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_NORMAL
    Slots = 1
    ScuttleDelay = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Locomotor = SET_TAXIING Wheels
  WeaponSet
    Conditions = WEAPON_RIDER1
    Weapon = PRIMARY BikeGun
    Weapon = SECONDARY BikeSniper
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
End
Object Hero
  KindOf = INFANTRY HERO SALVAGER
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY HeroRifle
    Weapon = SECONDARY HeroSniper
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Target
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
        body: oxide_hour_logic::body::BodyGlobals::new(&data.global_data),
        minefield: oxide_hour_logic::minefield::MinefieldGlobals::new(&data.global_data),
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

fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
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

/// Enters `rider` through its AI, as a player's order does.
fn enter(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, container: usize, rider: usize) {
    let module = pathfind::ai_module(list, rider).expect("the rider's AI");
    ai_enter(
        list,
        ctx,
        rider,
        module,
        container,
        oxide_hour_logic::module::CommandSource::Script,
    )
    .unwrap();
    for _ in 0..600 {
        pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
        update(list, ctx);
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter");
}

fn secondary(list: &ObjectList, object: usize) -> (u32, u32, WeaponStatus) {
    let weapon = list.objects[object].weapon_set.weapons[1]
        .as_ref()
        .expect("a secondary weapon");
    (
        weapon.when_we_can_fire_again,
        weapon.when_last_reload_started,
        weapon.status,
    )
}

fn set_secondary(
    list: &mut ObjectList,
    object: usize,
    next_shot: u32,
    reload_started: u32,
    status: WeaponStatus,
) {
    let weapon = list.objects[object].weapon_set.weapons[1]
        .as_mut()
        .expect("a secondary weapon");
    weapon.when_we_can_fire_again = next_shot;
    weapon.when_last_reload_started = reload_started;
    weapon.status = status;
}

#[test]
fn an_overlord_entering_a_tunnel_takes_its_undeployed_payload_out_of_the_world() {
    with_game(|list, ctx, mine| {
        let tunnel = spawn(list, ctx, b"Tunnel", mine, [100.0, 100.0, 0.0]);
        let overlord = spawn(list, ctx, b"Overlord", mine, [90.0, 100.0, 0.0]);
        // `OverlordContain::createPayload` makes the portable structure and
        // puts it on the overlord's list, riding on top rather than enclosed.
        let turret = overlord + 1;
        assert_eq!(contained(list, overlord), vec![turret]);
        assert_eq!(list.objects[turret].contained_by, Some(overlord));
        assert!(
            list.partition.data[turret].is_some(),
            "the portable structure rides on top, in the world"
        );

        enter(list, ctx, tunnel, overlord);

        assert_eq!(list.objects[overlord].contained_by, Some(tunnel));
        // `OpenContain::addOrRemoveObjFromWorld` walks the contained list
        // and removes what the container does not enclose: the first rider
        // here, since `OverlordContain::isEnclosingContainerFor` is false
        // for it (`reference/ea-OverlordContain.cpp:494-504`).
        assert!(list.partition.data[turret].is_none());
        assert_eq!(list.objects[turret].contained_by, Some(overlord));
    });
}

#[test]
fn a_hero_salvager_and_a_combat_bike_swap_their_secondary_weapon_timer_both_ways() {
    with_game(|list, ctx, mine| {
        let bike = spawn(list, ctx, b"Bike", mine, [100.0, 100.0, 0.0]);
        let hero = spawn(list, ctx, b"Hero", mine, [90.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", mine, [300.0, 300.0, 0.0]);
        // Fire once so both weapon sets are made, then give the hero's
        // secondary weapon known next-shot stats.
        fire_weapon_at_object(list, ctx, hero, 1, target).unwrap();
        set_secondary(list, hero, 500, 400, WeaponStatus::ReloadingClip);

        enter(list, ctx, bike, hero);
        // The bike's first `TransportContain::update` creates its (empty)
        // payload; `RiderChangeContain::onRemoving` extends
        // `TransportContain::onRemoving` only after that
        // (`reference/ea-RiderChangeContain.cpp:279-283`).
        update(list, ctx);

        assert_eq!(contained(list, bike), vec![hero]);
        // `TransportContain::onContaining`: the rider's timer goes to the
        // bike (`reference/ea-TransportContain.cpp:312-324`).
        assert_eq!(
            secondary(list, bike),
            (500, 400, WeaponStatus::ReloadingClip)
        );

        set_secondary(list, bike, 700, 600, WeaponStatus::OutOfAmmo);
        order_all_passengers_to_exit(list, ctx, bike, true).unwrap();
        assert_eq!(list.objects[hero].contained_by, None);
        // `TransportContain::onRemoving`: the bike's timer goes back to the
        // rider (`reference/ea-TransportContain.cpp:426-438`).
        assert_eq!(secondary(list, hero), (700, 600, WeaponStatus::OutOfAmmo));
    });
}

#[test]
fn a_past_secondary_timer_transfers_the_status_get_status_refreshes() {
    with_game(|list, ctx, mine| {
        let bike = spawn(list, ctx, b"Bike", mine, [100.0, 100.0, 0.0]);
        let hero = spawn(list, ctx, b"Hero", mine, [90.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", mine, [300.0, 300.0, 0.0]);
        fire_weapon_at_object(list, ctx, hero, 1, target).unwrap();
        // The stored status lags behind the frame: the shot is available
        // now, with a round in the clip, but the weapon still says it is
        // reloading. `Weapon::transferNextShotStatsFrom` asks `getStatus`
        // for the current frame first (`reference/ea-Weapon.cpp:3151-3156`
        // and `:2760-2779`), which refreshes this source to `READY_TO_FIRE`.
        set_secondary(list, hero, 0, 0, WeaponStatus::ReloadingClip);
        let source = list.objects[hero].weapon_set.weapons[1]
            .as_mut()
            .expect("a secondary weapon");
        source.ammo_in_clip = 1;
        source.pre_attack_finished_frame = 0;

        enter(list, ctx, bike, hero);

        assert_eq!(secondary(list, bike), (0, 0, WeaponStatus::ReadyToFire));
        // The source keeps the refreshed status, as in the original.
        assert_eq!(secondary(list, hero), (0, 0, WeaponStatus::ReadyToFire));
    });
}

#[test]
fn a_non_enclosed_payload_returns_to_the_world_when_its_container_exits_a_transport() {
    with_game(|list, ctx, mine| {
        let carrier = spawn(list, ctx, b"Carrier", mine, [100.0, 100.0, 0.0]);
        let overlord = spawn(list, ctx, b"Overlord", mine, [90.0, 100.0, 0.0]);
        let turret = overlord + 1;
        assert_eq!(contained(list, overlord), vec![turret]);

        enter(list, ctx, carrier, overlord);

        assert_eq!(list.objects[overlord].contained_by, Some(carrier));
        // Boarding the transport removed the overlord's first rider, which
        // the transport encloses through the overlord but the overlord does
        // not itself enclose (`reference/ea-OpenContain.cpp:262-278`).
        assert!(list.partition.data[turret].is_none());

        order_all_passengers_to_exit(list, ctx, carrier, true).unwrap();

        assert_eq!(list.objects[overlord].contained_by, None);
        // Leaving adds the rider back, and the same recursion brings the
        // non-enclosed first rider back with it
        // (`reference/ea-OpenContain.cpp:239-261`).
        assert!(list.partition.data[turret].is_some());
        assert_eq!(list.objects[turret].contained_by, Some(overlord));
    });
}
