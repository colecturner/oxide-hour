//! The GLA Stealth general's suicide weapons are leech-range weapons: retail
//! skips the maximum-range check for the template (`WeaponTemplate::
//! fireWeaponTemplate`, `reference/ea-Weapon.cpp:873-876`) and
//! `privateFireWeapon` records that the weapon has fired in leech-range mode
//! (`reference/ea-Weapon.cpp:2511-2515`). The AI attack state uses and resets
//! the recorded flag; that consumer is not ported yet, but the fire paths
//! must still reject neither the shot nor the template.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::weapon::WEAPON_RELOAD_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::command_button::do_command_button;
use oxide_hour_logic::frame;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::{
    fire_current_weapon_at_position, fire_weapon_at_object, Weapon, WeaponStatus,
};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io;
use std::path::Path;

// Weapon values follow the stock 1.04 definitions: `SuicideWeapon` and
// `TerroristSuicideWeapon` both have LeechRangeWeapon = Yes, AttackRange = 1.0,
// PrimaryDamage = 999999.0, PrimaryDamageRadius = 1.0,
// DamageDealtAtSelfPosition = Yes, RadiusDamageAffects = SELF SUICIDE,
// ClipSize = 1 and AutoReloadsClip = No.
const OBJECTS: &str = "\
PlayerTemplate FactionGLA
  Side = GLA
  PlayableSide = Yes
End
Weapon TerroristSuicideWeapon
  LeechRangeWeapon = Yes
  AttackRange = 1.0
  PrimaryDamage = 999999.0
  PrimaryDamageRadius = 1.0
  DamageDealtAtSelfPosition = Yes
  RadiusDamageAffects = SELF SUICIDE
  DamageType = EXPLOSION
  DeathType = SUICIDED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 0
  ClipSize = 1
  ClipReloadTime = 0
  AutoReloadsClip = No
End
Weapon SuicideWeapon
  LeechRangeWeapon = Yes
  AttackRange = 1.0
  PrimaryDamage = 999999.0
  PrimaryDamageRadius = 1.0
  DamageDealtAtSelfPosition = Yes
  RadiusDamageAffects = SELF SUICIDE
  DamageType = EXPLOSION
  DeathType = SUICIDED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 0
  ClipSize = 1
  ClipReloadTime = 0
  AutoReloadsClip = No
End
Weapon LeechGun
  LeechRangeWeapon = Yes
  AttackRange = 100.0
  PrimaryDamage = 1.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 0
  ClipSize = 1
  ClipReloadTime = 0
  AutoReloadsClip = No
End
Weapon PreAttackLeechGun
  LeechRangeWeapon = Yes
  AttackRange = 200.0
  PrimaryDamage = 1.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 0
  ClipSize = 1
  ClipReloadTime = 0
  AutoReloadsClip = No
  PreAttackDelay = 1000
  PreAttackType = PER_SHOT
End
Weapon PlainGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 0
  ClipSize = 1
  ClipReloadTime = 0
  AutoReloadsClip = No
End
CommandButton Command_SwitchPrimary
  Command = SWITCH_WEAPON
  WeaponSlot = PRIMARY
End
Object GLAInfantryTerrorist
  KindOf = INFANTRY
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TerroristSuicideWeapon
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object GLAVehicleBombTruck
  KindOf = VEHICLE
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY SuicideWeapon
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
End
Object LeechShooter
  KindOf = VEHICLE
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY LeechGun
  End
  WeaponSet
    Conditions = PLAYER_UPGRADE
    Weapon = PRIMARY LeechGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
End
Object PlainShooter
  KindOf = VEHICLE
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY PlainGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
End
Object LeechTurret
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = FireWeaponUpdate ModuleTag_Fire
    Weapon = LeechGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
End
Object PreAttackLeechShooter
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 300
  WeaponSet
    Conditions = None
    Weapon = PRIMARY PreAttackLeechGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
End
Object EnemyTank
  KindOf = VEHICLE
  VisionRange = 200
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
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
            DictValue::AsciiString("FactionGLA".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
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
    f(&mut list, &mut ctx, own);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn weapon(list: &ObjectList, object: usize) -> &Weapon {
    let set = &list.objects[object].weapon_set;
    set.weapons[set.current]
        .as_ref()
        .expect("the object's current weapon")
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

#[test]
fn terrorist_and_bomb_truck_suicide_weapons_fire_and_record_leech_range() {
    with_game(|list, ctx, own| {
        let target_team = ctx.players.players[0].default_team.unwrap();
        let target = spawn(list, ctx, b"EnemyTank", target_team, [300.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        for name in [b"GLAInfantryTerrorist".as_slice(), b"GLAVehicleBombTruck"] {
            let shooter = spawn(list, ctx, name, own, [100.0, 100.0, 0.0]);
            partition::update(list, ctx).unwrap();
            assert_eq!(body::health(&list.objects[shooter]), 100.0);

            // `Weapon::fireWeapon(source, target)` through the weapon set.
            fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();

            let weapon = weapon(list, shooter);
            assert!(
                weapon.leech_range_active,
                "{}",
                String::from_utf8_lossy(name)
            );
            assert!(weapon.has_leech_range());
            assert_eq!(weapon.ammo_in_clip, 0);
            assert_eq!(weapon.status, WeaponStatus::OutOfAmmo);
            // `DamageDealtAtSelfPosition` and `SELF SUICIDE` kill the firer,
            // not the far victim.
            assert_eq!(body::health(&list.objects[shooter]), 0.0);
            assert_eq!(body::health(&list.objects[target]), 100.0);
        }
    });
}

#[test]
fn a_non_leech_weapon_still_refuses_an_out_of_range_shot() {
    with_game(|list, ctx, own| {
        let target_team = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(list, ctx, b"PlainShooter", own, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"EnemyTank", target_team, [300.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // Beyond `AttackRange - PATHFIND_CELL_SIZE_F * 0.25`.
        fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();

        let weapon = weapon(list, shooter);
        assert!(!weapon.leech_range_active);
        assert!(!weapon.has_leech_range());
        // `privateFireWeapon` still spends the round; `fireWeaponTemplate`
        // only declined to deal damage.
        assert_eq!(weapon.ammo_in_clip, 0);
        assert_eq!(body::health(&list.objects[target]), 100.0);
    });
}

#[test]
fn a_position_shot_sets_the_leech_range_flag() {
    with_game(|list, ctx, own| {
        let target_team = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(list, ctx, b"LeechShooter", own, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"EnemyTank", target_team, [300.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // `Object::fireCurrentWeapon(const Coord3D*)`, beyond the template's
        // 100-unit range; the leech-range bypass lets the shot land.
        fire_current_weapon_at_position(list, ctx, shooter, [300.0, 100.0, 0.0]).unwrap();

        assert!(weapon(list, shooter).leech_range_active);
        assert_eq!(weapon(list, shooter).ammo_in_clip, 0);
        assert_eq!(body::health(&list.objects[target]), 99.0);
    });
}

#[test]
fn a_module_weapon_force_fire_sets_the_leech_range_flag() {
    with_game(|list, ctx, own| {
        let target_team = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(list, ctx, b"LeechTurret", own, [100.0, 100.0, 0.0]);
        // `FireWeaponUpdate` fires where its object stands.
        let target = spawn(list, ctx, b"EnemyTank", target_team, [100.5, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let module = list.objects[shooter]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::FireWeapon { .. }))
            .expect("a FireWeaponUpdate");

        // Made on frame 0, the module first updates on frame 1.
        frame::update_objects(list, ctx).unwrap();
        assert!(matches!(
            list.objects[shooter].modules[module].state,
            ModuleState::FireWeapon { .. }
        ));
        frame::update_objects(list, ctx).unwrap();

        let ModuleState::FireWeapon {
            weapon: Some(weapon),
            ..
        } = &list.objects[shooter].modules[module].state
        else {
            unreachable!("a loaded FireWeaponUpdate weapon");
        };
        assert!(weapon.leech_range_active);
        assert!(weapon.has_leech_range());
        assert_eq!(weapon.ammo_in_clip, 0);
        assert_eq!(body::health(&list.objects[target]), 99.0);
    });
}

#[test]
fn a_new_weapon_set_starts_with_leech_range_inactive_for_its_second_shot() {
    with_game(|list, ctx, own| {
        let target_team = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(list, ctx, b"LeechShooter", own, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"EnemyTank", target_team, [300.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();
        assert!(weapon(list, shooter).leech_range_active);
        assert_eq!(body::health(&list.objects[target]), 99.0);

        // A weapon set change constructs fresh `Weapon`s, and the retail
        // constructor/copy starts `m_leechWeaponRangeActive` false
        // (`reference/ea-Weapon.cpp:1760,1781,1803`); only the attack
        // state's abort clears a live weapon (`:5714`), and that reset is
        // still pending in `ai/attack.rs`.
        list.objects[shooter].weapon_set_flags |= 1 << 3; // WEAPONSET_PLAYER_UPGRADE
        do_command_button(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_SwitchPrimary"),
            CommandSource::Script,
        )
        .unwrap();
        let fresh = weapon(list, shooter);
        assert!(!fresh.leech_range_active);
        assert_eq!(fresh.ammo_in_clip, 1);

        fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();
        assert!(weapon(list, shooter).leech_range_active);
        assert_eq!(body::health(&list.objects[target]), 98.0);
        assert_eq!(weapon(list, shooter).ammo_in_clip, 0);
    });
}

#[test]
fn pre_fire_weapon_sets_the_leech_range_flag_during_its_pre_attack_delay() {
    with_game(|list, ctx, own| {
        let target_team = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(
            list,
            ctx,
            b"PreAttackLeechShooter",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"EnemyTank", target_team, [150.0, 100.0, 0.0]);
        // A player's attack needs an enemy: a neutral victim without
        // script targetability is refused (`reference/ea-WeaponSet.cpp:554-565`).
        ctx.players.players[1]
            .relations
            .insert(0, oxide_hour_logic::player::Relationship::Enemies);
        partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            target,
            i32::MAX,
            CommandSource::Player,
        )
        .unwrap();

        let mut saw_pre_attack = false;
        for _ in 0..120 {
            frame::update_objects(list, ctx).unwrap();
            let weapon = weapon(list, shooter);
            if weapon.pre_attack_finished_frame == 0 {
                continue;
            }
            assert!(
                weapon.pre_attack_finished_frame > ctx.frame,
                "still in the pre-attack delay"
            );
            assert!(weapon.leech_range_active);
            assert!(weapon.has_leech_range());
            saw_pre_attack = true;
            break;
        }
        assert!(saw_pre_attack, "the attack entered its pre-attack delay");
    });
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Reads the stock weapon INI and checks the two suicide weapons the GLA
/// Stealth general's terrorist and bomb truck carry. Skips without an
/// installation.
#[test]
fn a_local_installation_defines_the_gla_suicide_weapons_as_leech_range() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
    let mut data = GameData::default();
    let mut loaded = false;
    for name in [
        b"Data\\INI\\Default\\Weapon.ini".as_slice(),
        b"Data\\INI\\Weapon.ini",
    ] {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes)?.is_none() {
            continue;
        }
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {error:?}", String::from_utf8_lossy(name)),
                )
            })?;
        loaded = true;
    }
    if !loaded {
        eprintln!("skipped: the installation has no Weapon.ini");
        return Ok(());
    }
    for name in [b"TerroristSuicideWeapon".as_slice(), b"SuicideWeapon"] {
        let template = data
            .weapons
            .templates
            .iter()
            .find(|weapon| weapon.name == name)
            .unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(name)));
        assert!(
            template.leech_range_weapon,
            "{}",
            String::from_utf8_lossy(name)
        );
        assert_eq!(template.attack_range, 1.0);
        assert_eq!(template.clip_size, 1);
        assert_eq!(WEAPON_RELOAD_NAMES[template.reload_type], "NO");
        assert_eq!(template.primary_damage, 999999.0);
    }
    Ok(())
}
