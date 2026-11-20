//! `Weapon::estimateWeaponDamage`'s out-of-ammo guard (Weapon.cpp): a live
//! weapon whose effective `getStatus` is `OUT_OF_AMMO` does no damage unless
//! its `AutoReloadsClip` is `YES`. A module weapon with no weapon-set slot
//! has no live weapon to ask and keeps `estimateWeaponTemplateDamage`'s
//! previous estimate.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::weapon::WeaponTemplate;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai::mood;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::{Weapon, WeaponStatus};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Armor FullArmor
  Armor = Default 100%
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 10
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon RocketNoAuto
  AttackRange = 100.0
  PrimaryDamage = 100.0
  DelayBetweenShots = 1
  ClipSize = 1
  AutoReloadsClip = No
  ClipReloadTime = 100
  DeathType = NORMAL
End
Weapon RocketAuto
  AttackRange = 100.0
  PrimaryDamage = 100.0
  DelayBetweenShots = 1
  ClipSize = 1
  AutoReloadsClip = Yes
  ClipReloadTime = 100
  DeathType = NORMAL
End
Weapon ModuleRocket
  AttackRange = 100.0
  PrimaryDamage = 100.0
  DelayBetweenShots = 1
  ClipSize = 1
  AutoReloadsClip = No
  ClipReloadTime = 100
  DeathType = NORMAL
End
Object ShooterNoAuto
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RocketNoAuto
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object ShooterAuto
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RocketAuto
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object DuplicateShooter
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RocketNoAuto
    Weapon = SECONDARY RocketNoAuto
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object ModuleShooter
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = FireWeaponUpdate ModuleTag_Fire
    Weapon = ModuleRocket
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Victim
  KindOf = STRUCTURE IMMOBILE
  ArmorSet
    Armor = FullArmor
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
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
    let theirs = players.players[0].default_team.unwrap();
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
    f(&mut list, &mut ctx, own, theirs);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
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

fn weapon_template<'a>(ctx: &'a NewObjectContext<'_>, name: &[u8]) -> &'a WeaponTemplate {
    ctx.weapons
        .templates
        .iter()
        .find(|w| w.name.eq_ignore_ascii_case(name))
        .expect("a weapon template")
}

fn live_weapon(list: &ObjectList, object: usize) -> &Weapon {
    let set = &list.objects[object].weapon_set;
    set.weapons[0].as_ref().expect("a loaded weapon")
}

fn live_weapon_mut(list: &mut ObjectList, object: usize) -> &mut Weapon {
    list.objects[object].weapon_set.weapons[0]
        .as_mut()
        .expect("a loaded weapon")
}

fn module_weapon_mut(list: &mut ObjectList, object: usize) -> &mut Weapon {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::FireWeapon { .. }))
        .expect("a FireWeaponUpdate");
    let ModuleState::FireWeapon {
        weapon: Some(weapon),
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a FireWeaponUpdate's weapon");
    };
    weapon
}

fn start_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    shooter: usize,
    victim: usize,
) {
    let module = ai_module(list, shooter);
    ai_attack_object_with_max_shots(
        list,
        ctx,
        shooter,
        module,
        victim,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
}

fn advance_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    done: impl Fn(&ObjectList) -> bool,
) {
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if done(list) {
            return;
        }
    }
    panic!("the expected state was not reached");
}

#[test]
fn a_live_clip_that_does_not_auto_reload_estimates_nothing_once_empty() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"ShooterNoAuto", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"Victim", [150.0, 100.0, 0.0], theirs);
        partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim);

        assert_eq!(live_weapon(list, shooter).ammo_in_clip, 1);
        assert_eq!(
            mood::estimate_weapon_damage(
                list,
                ctx,
                shooter,
                victim,
                weapon_template(ctx, b"RocketNoAuto")
            )
            .unwrap(),
            100.0
        );
        assert!(mood::is_able_to_attack_specific_object(
            list,
            ctx,
            shooter,
            victim,
            CommandSource::Ai
        )
        .unwrap());

        advance_until(list, ctx, |list| {
            live_weapon(list, shooter).ammo_in_clip == 0
        });
        assert_eq!(live_weapon(list, shooter).status, WeaponStatus::OutOfAmmo);
        assert_eq!(
            mood::estimate_weapon_damage(
                list,
                ctx,
                shooter,
                victim,
                weapon_template(ctx, b"RocketNoAuto")
            )
            .unwrap(),
            0.0
        );
        assert!(!mood::is_able_to_attack_specific_object(
            list,
            ctx,
            shooter,
            victim,
            CommandSource::Ai
        )
        .unwrap());

        // A non-auto empty clip's original wait is `0x7fffffff`; once its
        // time has come, `getStatus` still reads the empty clip.
        live_weapon_mut(list, shooter).when_we_can_fire_again = ctx.frame;
        assert_eq!(
            mood::estimate_weapon_damage(
                list,
                ctx,
                shooter,
                victim,
                weapon_template(ctx, b"RocketNoAuto")
            )
            .unwrap(),
            0.0
        );
    });
}

#[test]
fn a_loaded_duplicate_template_slot_is_chosen_over_an_empty_one() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"DuplicateShooter", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"Victim", [150.0, 100.0, 0.0], theirs);
        partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim);

        let set = &list.objects[shooter].weapon_set;
        assert_eq!(set.current, 0);
        assert_eq!(set.weapons[0].as_ref().unwrap().ammo_in_clip, 1);
        assert_eq!(set.weapons[1].as_ref().unwrap().ammo_in_clip, 1);

        // The primary copy's non-auto clip is empty and its wait has passed.
        let weapon = list.objects[shooter].weapon_set.weapons[0]
            .as_mut()
            .expect("the primary weapon");
        weapon.ammo_in_clip = 0;
        weapon.status = WeaponStatus::OutOfAmmo;
        weapon.when_we_can_fire_again = ctx.frame;

        start_attack(list, ctx, shooter, victim);
        let set = &list.objects[shooter].weapon_set;
        assert_eq!(set.current, 1);
        assert_eq!(set.weapons[1].as_ref().unwrap().ammo_in_clip, 1);
    });
}

#[test]
fn an_empty_clip_that_auto_reloads_still_estimates_its_damage() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"ShooterAuto", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"Victim", [150.0, 100.0, 0.0], theirs);
        partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim);

        assert_eq!(
            mood::estimate_weapon_damage(
                list,
                ctx,
                shooter,
                victim,
                weapon_template(ctx, b"RocketAuto")
            )
            .unwrap(),
            100.0
        );
        // The shot empties and reloads the clip at once.
        advance_until(list, ctx, |list| {
            live_weapon(list, shooter).last_fire_frame != 0
        });
        assert_eq!(live_weapon(list, shooter).ammo_in_clip, 1);
        assert_eq!(
            mood::estimate_weapon_damage(
                list,
                ctx,
                shooter,
                victim,
                weapon_template(ctx, b"RocketAuto")
            )
            .unwrap(),
            100.0
        );

        // Auto-reload refills the clip in the same shot, so put the live
        // weapon in the original's empty `OUT_OF_AMMO` state directly: the
        // auto-reload exemption still gives it its full damage.
        let weapon = live_weapon_mut(list, shooter);
        weapon.ammo_in_clip = 0;
        weapon.status = WeaponStatus::OutOfAmmo;
        weapon.when_we_can_fire_again = ctx.frame;
        assert_eq!(
            mood::estimate_weapon_damage(
                list,
                ctx,
                shooter,
                victim,
                weapon_template(ctx, b"RocketAuto")
            )
            .unwrap(),
            100.0
        );
    });
}

#[test]
fn pre_attack_and_reloading_clips_keep_their_full_estimate() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"ShooterNoAuto", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"Victim", [150.0, 100.0, 0.0], theirs);
        partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim);
        let rocket = weapon_template(ctx, b"RocketNoAuto");

        live_weapon_mut(list, shooter).pre_attack_finished_frame = ctx.frame + 100;
        assert_eq!(
            mood::estimate_weapon_damage(list, ctx, shooter, victim, rocket).unwrap(),
            100.0
        );

        let weapon = live_weapon_mut(list, shooter);
        weapon.pre_attack_finished_frame = 0;
        weapon.ammo_in_clip = 0;
        weapon.status = WeaponStatus::ReloadingClip;
        weapon.when_we_can_fire_again = ctx.frame + 100;
        assert_eq!(
            mood::estimate_weapon_damage(list, ctx, shooter, victim, rocket).unwrap(),
            100.0
        );
    });
}

#[test]
fn a_module_weapon_without_a_weapon_set_slot_keeps_its_old_estimate() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"ModuleShooter", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"Victim", [150.0, 100.0, 0.0], theirs);
        assert!(list.objects[shooter]
            .weapon_set
            .weapons
            .iter()
            .all(Option::is_none));

        let weapon = module_weapon_mut(list, shooter);
        weapon.ammo_in_clip = 0;
        weapon.status = WeaponStatus::OutOfAmmo;
        weapon.when_we_can_fire_again = ctx.frame;
        let module_rocket = weapon_template(ctx, b"ModuleRocket");
        assert_eq!(
            mood::estimate_weapon_damage(list, ctx, shooter, victim, module_rocket).unwrap(),
            100.0
        );
    });
}
