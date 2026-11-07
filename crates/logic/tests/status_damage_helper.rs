//! `StatusDamageHelper` and `Object::doStatusDamage` through a real INI and
//! the object lifecycle. The stock `DAMAGE_STATUS` weapon is the Avenger's
//! `AvengerTargetDesignator` (200 msec, `FAERIE_FIRE`); the Microwave
//! tank's stock weapons are `SUBDUAL_VEHICLE`/`SUBDUAL_BUILDING`, not
//! status damage.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::weapon::OBJECT_STATUS_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{Helper, ModuleKind};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::status_damage::{
    status_duration_from_msecs, StatusDamageHelper, OBJECT_STATUS_NONE,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::update::UPDATE_SLEEP_FOREVER;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io;
use std::path::Path;

/// The retail `AvengerTargetDesignator` block: a 200 msec
/// `DamageStatusType = FAERIE_FIRE` hit.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon AvengerTargetDesignator
  PrimaryDamage = 200.0
  PrimaryDamageRadius = 0.0
  AttackRange = 200.0
  DamageType = STATUS
  DamageStatusType = FAERIE_FIRE
  DeathType = NORMAL
  WeaponSpeed = 999999.0
  DelayBetweenShots = 200
  ClipSize = 0
  ClipReloadTime = 0
End
Object StatusTarget
  KindOf = VEHICLE
  VisionRange = 0
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY AvengerTargetDesignator
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1`, both America.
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

/// A game with a flat 200 by 200 map, so the object lifecycle has a
/// pathfinder and partition.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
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
    f(&mut list, &mut ctx);
}

/// The one status type, by its `OBJECT_STATUS_NAMES` index.
fn status_index(name: &str) -> usize {
    OBJECT_STATUS_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a status type")
}

/// `StatusTarget`, made through the real object constructor.
fn spawn_target(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> usize {
    let template = ctx
        .things
        .find_index(b"StatusTarget")
        .expect("a status target template");
    let team = ctx.players.players[1].default_team;
    new_object(list, ctx, template, team, 0).unwrap()
}

#[test]
fn the_avenger_status_weapon_applies_faerie_fire_for_the_converted_frames() {
    with_game(|list, ctx| {
        let key = ctx
            .weapons
            .find(b"AvengerTargetDesignator", ctx.name_keys)
            .expect("AvengerTargetDesignator");
        let weapon = ctx.weapons.get(key).expect("a weapon").clone();
        assert_eq!(DAMAGE_TYPE_NAMES[weapon.damage_type], "STATUS");
        assert_eq!(
            OBJECT_STATUS_NAMES[weapon.damage_status_type],
            "FAERIE_FIRE"
        );
        assert_eq!(weapon.primary_damage, 200.0);
        // ConvertDurationFromMsecsToFrames(200) is 6.0. Retail's
        // fast_float_ceil adds just under one before truncating, so
        // REAL_TO_INT_CEIL(6.0) is 7, not 6.
        let duration = status_duration_from_msecs(weapon.primary_damage);
        assert_eq!(duration, 7.0);

        let target = spawn_target(list, ctx);
        assert!(list.objects[target]
            .modules
            .iter()
            .any(|m| { m.kind == ModuleKind::Helper(Helper::StatusDamage) }));
        assert_eq!(body::health(&list.objects[target]), 100.0);

        let mut helper = StatusDamageHelper::new();
        let now = ctx.frame;
        let wake = helper
            .do_status_damage(list, ctx, target, weapon.damage_status_type, duration)
            .unwrap();
        assert_eq!(wake, 7);
        assert_eq!(helper.status_to_heal, weapon.damage_status_type);
        assert_eq!(helper.frame_to_heal, now + 7);
        let faerie_fire = status_bit("FAERIE_FIRE");
        assert_ne!(list.objects[target].status & faerie_fire, 0);
        // `DAMAGE_STATUS` is no health damage.
        assert_eq!(body::health(&list.objects[target]), 100.0);

        ctx.frame = helper.frame_to_heal;
        assert_eq!(
            helper.update(list, ctx, target).unwrap(),
            UPDATE_SLEEP_FOREVER
        );
        assert_eq!(helper.status_to_heal, OBJECT_STATUS_NONE);
        assert_eq!(helper.frame_to_heal, 0);
        assert_eq!(list.objects[target].status & faerie_fire, 0);
        assert_eq!(body::health(&list.objects[target]), 100.0);
    });
}

#[test]
fn reapplying_the_same_status_resets_its_timer() {
    with_game(|list, ctx| {
        let target = spawn_target(list, ctx);
        let faerie_fire = status_index("FAERIE_FIRE");
        let mut helper = StatusDamageHelper::new();

        helper
            .do_status_damage(list, ctx, target, faerie_fire, 6.0)
            .unwrap();
        assert_eq!(helper.frame_to_heal, 6);
        assert_ne!(list.objects[target].status & status_bit("FAERIE_FIRE"), 0);

        ctx.frame = 2;
        let wake = helper
            .do_status_damage(list, ctx, target, faerie_fire, 10.0)
            .unwrap();
        assert_eq!(wake, 10);
        assert_eq!(helper.status_to_heal, faerie_fire);
        assert_eq!(helper.frame_to_heal, 12);
        assert_ne!(list.objects[target].status & status_bit("FAERIE_FIRE"), 0);

        ctx.frame = helper.frame_to_heal;
        helper.update(list, ctx, target).unwrap();
        assert_eq!(list.objects[target].status & status_bit("FAERIE_FIRE"), 0);
    });
}

#[test]
fn a_different_status_clears_the_old_one_first_and_leaves_others_alone() {
    with_game(|list, ctx| {
        let target = spawn_target(list, ctx);
        let faerie_fire = status_index("FAERIE_FIRE");
        let aflame = status_index("AFLAME");
        let mut helper = StatusDamageHelper::new();

        helper
            .do_status_damage(list, ctx, target, faerie_fire, 6.0)
            .unwrap();
        // Another source's status must survive the helper's clearing.
        list.objects[target].status |= status_bit("BURNED");

        ctx.frame = 2;
        helper
            .do_status_damage(list, ctx, target, aflame, 4.0)
            .unwrap();
        assert_eq!(helper.status_to_heal, aflame);
        assert_eq!(helper.frame_to_heal, 6);
        assert_eq!(list.objects[target].status & status_bit("FAERIE_FIRE"), 0);
        assert_ne!(list.objects[target].status & status_bit("AFLAME"), 0);
        assert_ne!(list.objects[target].status & status_bit("BURNED"), 0);
    });
}

#[test]
fn a_zero_duration_status_clears_on_its_update() {
    with_game(|list, ctx| {
        let target = spawn_target(list, ctx);
        let faerie_fire = status_index("FAERIE_FIRE");
        let mut helper = StatusDamageHelper::new();

        ctx.frame = 5;
        let wake = helper
            .do_status_damage(list, ctx, target, faerie_fire, 0.0)
            .unwrap();
        assert_eq!(wake, 0);
        assert_eq!(helper.frame_to_heal, 5);
        assert_ne!(list.objects[target].status & status_bit("FAERIE_FIRE"), 0);

        helper.update(list, ctx, target).unwrap();
        assert_eq!(helper.status_to_heal, OBJECT_STATUS_NONE);
        assert_eq!(list.objects[target].status & status_bit("FAERIE_FIRE"), 0);
    });
}

fn read(fs: &mut FileSystem, name: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let found = fs.copy(name, &mut data).unwrap();
    assert!(found.is_some(), "missing {}", String::from_utf8_lossy(name));
    data
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir>
/// [IRON_DUNES_BASE_INSTALL=<Generals dir>]. Reads only.
#[test]
fn the_retail_weapon_ini_has_the_same_avenger_status_values() -> io::Result<()> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
    let bytes = read(&mut fs, b"Data\\INI\\Weapon.ini");
    let mut data = GameData::default();
    data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    let key = data
        .weapons
        .find(b"AvengerTargetDesignator", &mut data.name_keys)
        .expect("AvengerTargetDesignator");
    let weapon = data.weapons.get(key).expect("a weapon");
    assert_eq!(DAMAGE_TYPE_NAMES[weapon.damage_type], "STATUS");
    assert_eq!(
        OBJECT_STATUS_NAMES[weapon.damage_status_type],
        "FAERIE_FIRE"
    );
    assert_eq!(weapon.primary_damage, 200.0);
    // `REAL_TO_INT_CEIL`'s `fast_float_ceil(6.0)` is 7.
    assert_eq!(status_duration_from_msecs(weapon.primary_damage), 7.0);

    // The stock Microwave tank's weapons disable through subdual damage;
    // they are not `DAMAGE_STATUS`.
    let microwave_key = data
        .weapons
        .find(b"MicrowaveTankVehicleDisabler", &mut data.name_keys)
        .expect("MicrowaveTankVehicleDisabler");
    let microwave = data.weapons.get(microwave_key).expect("a weapon");
    assert_eq!(DAMAGE_TYPE_NAMES[microwave.damage_type], "SUBDUAL_VEHICLE");
    assert_eq!(OBJECT_STATUS_NAMES[microwave.damage_status_type], "NONE");
    Ok(())
}
