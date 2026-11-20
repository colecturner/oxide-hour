//! `WeaponSet::weaponSetOnWeaponBonusChange` and `Weapon::onWeaponBonusChange`
//! (`reference/ea-WeaponSet.cpp:417-427`, `reference/ea-Weapon.cpp:1959-1998`)
//! through the port's public condition and lock entry points. The expected
//! delays are the original's `REAL_TO_INT_FLOOR(delay / rateOfFire)` and its
//! `GameLogicRandomValue(min, max)` draw, in weapon-slot order.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::firing_tracker;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::weapon::{
    fire_weapon_at_object, release_weapon_lock, set_weapon_bonus_condition, WeaponLock,
    WeaponStatus,
};
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `WEAPONBONUSCONDITION_HORDE`, the second entry of `WEAPON_BONUS_NAMES`.
const HORDE: u32 = 1 << 1;
/// `WEAPONBONUSCONDITION_VETERAN`, the tenth entry of `WEAPON_BONUS_NAMES`.
const VETERAN: u32 = 1 << 9;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
; A fixed 1000 ms between shots (30 frames) and a clip reload of 1001 so
; the 200% and 150% rate-of-fire bonuses both need a floor.
Weapon MixedRifle
  PrimaryDamage = 0.0
  AttackRange = 300.0
  DelayBetweenShots = 1000
  ClipSize = 4
  ClipReloadTime = 1001
  WeaponBonus = VETERAN RATE_OF_FIRE 200%
  WeaponBonus = ELITE RATE_OF_FIRE 400%
  WeaponBonus = HORDE RATE_OF_FIRE 150%
End
; A random 100-200 ms between shots (3-6 frames), and the same 200% bonus.
Weapon BonusRifle
  PrimaryDamage = 0.0
  AttackRange = 300.0
  DelayBetweenShots = Min:100 Max:200
  ClipSize = 4
  ClipReloadTime = 1001
  WeaponBonus = VETERAN RATE_OF_FIRE 200%
End
Weapon SecondaryGun
  PrimaryDamage = 0.0
  AttackRange = 300.0
  DelayBetweenShots = 1000
  ClipSize = 4
  ClipReloadTime = 901
  WeaponBonus = VETERAN RATE_OF_FIRE 200%
End
Weapon TertiaryGun
  PrimaryDamage = 0.0
  AttackRange = 300.0
  DelayBetweenShots = 1000
  ClipSize = 4
  ClipReloadTime = 501
  WeaponBonus = VETERAN RATE_OF_FIRE 200%
End
Weapon TrackerRifle
  PrimaryDamage = 0.0
  AttackRange = 300.0
  DelayBetweenShots = 100
  ClipSize = 4
  ClipReloadTime = 1000
  ContinuousFireOne = 2
  ContinuousFireTwo = 4
  ContinuousFireCoast = 1000
  AutoReloadWhenIdle = 1000
End
Object Reloader
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY MixedRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Randomer
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY BonusRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TripleGun
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY BonusRifle
    Weapon = SECONDARY SecondaryGun
    Weapon = TERTIARY TertiaryGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TripleRandom
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY BonusRifle
    Weapon = SECONDARY BonusRifle
    Weapon = TERTIARY BonusRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object SharedTripleGun
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    ShareWeaponReloadTime = Yes
    Weapon = PRIMARY BonusRifle
    Weapon = SECONDARY SecondaryGun
    Weapon = TERTIARY TertiaryGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
; ShockWave's Lazr_PaladinTankGun timing: 133 ms between shots (4 frames)
; and a 100 ms coast (3 frames), here with a faster fire at burning targets.
Weapon FaerieRifle
  PrimaryDamage = 0.0
  AttackRange = 300.0
  DelayBetweenShots = 133
  ContinuousFireOne = 10
  ContinuousFireTwo = 20
  ContinuousFireCoast = 100
  WeaponBonus = TARGET_FAERIE_FIRE RATE_OF_FIRE 200%
End
Object FaerieTracker
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY FaerieRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Tracker
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY TrackerRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
; One round a clip: every kill empties it into a reload.
Weapon PromotingRifle
  PrimaryDamage = 10.0
  AttackRange = 300.0
  DelayBetweenShots = 1000
  ClipSize = 1
  ClipReloadTime = 1001
  WeaponBonus = VETERAN RATE_OF_FIRE 200%
End
Object Promoter
  KindOf = VEHICLE CAN_ATTACK
  IsTrainable = Yes
  ExperienceRequired = 0 5 100 200
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY PromotingRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Fodder
  KindOf = VEHICLE
  ExperienceValue = 5 5 5 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TargetDummy
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000
    InitialHealth = 100000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object NoWeapons
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Enemy", false)] {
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
    players.players[1]
        .relations
        .insert(2, iron_dunes_logic::player::Relationship::Enemies);
    players.players[2]
        .relations
        .insert(1, iron_dunes_logic::player::Relationship::Enemies);
    let player = players.local;
    let mut list = ObjectList::default();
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
    f(&mut list, &mut ctx, player);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

/// Fire the primary weapon once, which loads every slot of the object's
/// weapon set (`update_weapon_set`) and leaves the primary between shots.
fn load_and_fire(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    firer: usize,
    target: usize,
) {
    fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();
}

fn weapon(list: &ObjectList, object: usize, slot: usize) -> &iron_dunes_logic::weapon::Weapon {
    list.objects[object].weapon_set.weapons[slot]
        .as_ref()
        .expect("a loaded weapon")
}

fn weapon_mut(
    list: &mut ObjectList,
    object: usize,
    slot: usize,
) -> &mut iron_dunes_logic::weapon::Weapon {
    list.objects[object].weapon_set.weapons[slot]
        .as_mut()
        .expect("a loaded weapon")
}

#[test]
fn a_reloading_clip_rescales_its_clip_reload_time() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Reloader", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        load_and_fire(list, ctx, firer, target);

        let key = weapon(list, firer, 0).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        // 1001 ms is 31 logic frames (rounded up from 30.03).
        let clip_reload = template.clip_reload_time;
        assert_eq!(clip_reload, 31);
        let veteran = (clip_reload as f32 / 2.0).floor() as u32;
        let horde = (clip_reload as f32 / 1.5).floor() as u32;
        assert_eq!((veteran, horde), (15, 20), "the result floors");

        ctx.frame = 10;
        {
            let gun = weapon_mut(list, firer, 0);
            gun.status = WeaponStatus::ReloadingClip;
            gun.ammo_in_clip = 4;
            gun.when_last_reload_started = 0;
            gun.when_we_can_fire_again = 10_000;
        }
        let before = ctx.random.state();
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        assert_eq!(ctx.random.state(), before, "a clip reload draws nothing");
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.status, WeaponStatus::ReloadingClip);
        assert_eq!(gun.ammo_in_clip, 4);
        assert_eq!(gun.when_last_reload_started, 10);
        assert_eq!(gun.when_we_can_fire_again, 10 + veteran);

        // Clearing the condition restarts it at the unmodified reload time.
        ctx.frame = 20;
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, false).unwrap();
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.when_last_reload_started, 20);
        assert_eq!(gun.when_we_can_fire_again, 20 + clip_reload);

        // The 150% bonus gives floor(31 / 1.5) = 20.
        set_weapon_bonus_condition(list, ctx, firer, HORDE, true).unwrap();
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.when_last_reload_started, 20);
        assert_eq!(gun.when_we_can_fire_again, 20 + horde);

        // Both conditions add their share: 1 + (2 - 1) + (1.5 - 1) = 2.5,
        // so floor(31 / 2.5) = 12.
        ctx.frame = 30;
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        let stacked = (clip_reload as f32 / 2.5).floor() as u32;
        assert_eq!(stacked, 12);
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.when_last_reload_started, 30);
        assert_eq!(gun.when_we_can_fire_again, 30 + stacked);
    });
}

#[test]
fn an_object_without_a_weapon_set_ignores_bonus_conditions() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"NoWeapons", team);
        assert!(
            !list.objects[firer].weapon_set.made,
            "a template with no weapon sets never selects one"
        );
        assert_eq!(list.objects[firer].weapon_set.set, None);
        ctx.frame = 5;
        let before = ctx.random.state();
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        assert_eq!(ctx.random.state(), before);
        assert!(list.objects[firer]
            .weapon_set
            .weapons
            .iter()
            .all(Option::is_none));
        assert_eq!(list.objects[firer].weapon_set.lock, WeaponLock::NotLocked);
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & VETERAN,
            VETERAN
        );
    });
}

#[test]
fn between_shot_delay_is_redrawn_with_the_new_rate_of_fire() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Randomer", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        load_and_fire(list, ctx, firer, target);

        let key = weapon(list, firer, 0).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        // 100-200 ms is 3-6 logic frames.
        assert_eq!(
            (
                template.min_delay_between_shots,
                template.max_delay_between_shots
            ),
            (3, 6)
        );

        ctx.frame = 7;
        {
            let gun = weapon_mut(list, firer, 0);
            gun.status = WeaponStatus::BetweenFiringShots;
            gun.when_last_reload_started = 3;
            gun.when_we_can_fire_again = 100_000;
        }
        let mut expected = ctx.random.clone();
        let draw = expected.inclusive_i32(3, 6);
        let delay = (draw as f32 / 2.0).floor() as u32;
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        assert_eq!(
            ctx.random.state(),
            expected.state(),
            "one draw in the template's inclusive range"
        );
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.status, WeaponStatus::BetweenFiringShots);
        assert_eq!(gun.when_last_reload_started, 7);
        assert_eq!(gun.when_we_can_fire_again, 7 + delay);
    });
}

#[test]
fn an_equal_bounds_between_shot_delay_is_not_drawn() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Reloader", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        load_and_fire(list, ctx, firer, target);

        let key = weapon(list, firer, 0).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        let delay = template.min_delay_between_shots;
        assert_eq!(delay, 30, "1000 ms is 30 logic frames");
        assert_eq!(template.max_delay_between_shots, delay);

        ctx.frame = 7;
        {
            let gun = weapon_mut(list, firer, 0);
            gun.status = WeaponStatus::BetweenFiringShots;
            gun.when_last_reload_started = 3;
            gun.when_we_can_fire_again = 100_000;
        }
        let before = ctx.random.state();
        // The 150% bonus gives floor(30 / 1.5) = 20.
        let expected = (delay as f32 / 1.5).floor() as u32;
        assert_eq!(expected, 20);
        set_weapon_bonus_condition(list, ctx, firer, HORDE, true).unwrap();
        assert_eq!(
            ctx.random.state(),
            before,
            "equal min and max do not ask GameLogicRandomValue"
        );
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.status, WeaponStatus::BetweenFiringShots);
        assert_eq!(gun.when_last_reload_started, 7);
        assert_eq!(gun.when_we_can_fire_again, 7 + expected);
    });
}

#[test]
fn only_reloading_and_between_shot_weapons_are_rescaled() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"TripleGun", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        load_and_fire(list, ctx, firer, target);

        ctx.frame = 11;
        {
            let primary = weapon_mut(list, firer, 0);
            primary.status = WeaponStatus::BetweenFiringShots;
            primary.when_last_reload_started = 1;
            primary.when_we_can_fire_again = 100_000;
        }
        {
            let secondary = weapon_mut(list, firer, 1);
            secondary.status = WeaponStatus::ReadyToFire;
            secondary.when_last_reload_started = 41;
            secondary.when_we_can_fire_again = 100_000;
        }
        {
            let tertiary = weapon_mut(list, firer, 2);
            tertiary.status = WeaponStatus::OutOfAmmo;
            tertiary.ammo_in_clip = 0;
            tertiary.when_last_reload_started = 42;
            tertiary.when_we_can_fire_again = 100_000;
        }
        let key = weapon(list, firer, 0).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        let (min, max) = (
            template.min_delay_between_shots,
            template.max_delay_between_shots,
        );
        let mut expected = ctx.random.clone();
        let draw = expected.inclusive_i32(min, max);
        let delay = (draw as f32 / 2.0).floor() as u32;
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        assert_eq!(ctx.random.state(), expected.state());
        let primary = weapon(list, firer, 0);
        assert_eq!(primary.when_last_reload_started, 11);
        assert_eq!(primary.when_we_can_fire_again, 11 + delay);
        for (slot, status, last) in [
            (1, WeaponStatus::ReadyToFire, 41),
            (2, WeaponStatus::OutOfAmmo, 42),
        ] {
            let gun = weapon(list, firer, slot);
            assert_eq!(gun.status, status);
            assert_eq!(gun.when_last_reload_started, last);
            assert_eq!(gun.when_we_can_fire_again, 100_000);
        }
        assert_eq!(weapon(list, firer, 2).ammo_in_clip, 0);
    });
}

#[test]
fn each_between_shot_weapon_draws_once_in_slot_order() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"TripleRandom", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        load_and_fire(list, ctx, firer, target);

        ctx.frame = 13;
        for slot in 0..3 {
            let gun = weapon_mut(list, firer, slot);
            gun.status = WeaponStatus::BetweenFiringShots;
            gun.when_last_reload_started = 0;
            gun.when_we_can_fire_again = 100_000;
        }
        let key = weapon(list, firer, 0).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        let (min, max) = (
            template.min_delay_between_shots,
            template.max_delay_between_shots,
        );
        let mut expected = ctx.random.clone();
        let delays: Vec<u32> = (0..3)
            .map(|_| {
                let draw = expected.inclusive_i32(min, max);
                (draw as f32 / 2.0).floor() as u32
            })
            .collect();
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        assert_eq!(
            ctx.random.state(),
            expected.state(),
            "three draws, in slots"
        );
        for (slot, delay) in delays.into_iter().enumerate() {
            let gun = weapon(list, firer, slot);
            assert_eq!(gun.status, WeaponStatus::BetweenFiringShots);
            assert_eq!(gun.when_last_reload_started, 13);
            assert_eq!(gun.when_we_can_fire_again, 13 + delay);
        }
    });
}

#[test]
fn a_shared_reload_time_takes_the_last_slots_new_frame() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"SharedTripleGun", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        load_and_fire(list, ctx, firer, target);

        // 501 ms is 16 logic frames; the 200% bonus halves it to 8.
        let key = weapon(list, firer, 2).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        let tertiary_reload = template.clip_reload_time;
        assert_eq!(tertiary_reload, 16);
        let expected = (tertiary_reload as f32 / 2.0).floor() as u32;
        assert_eq!(expected, 8);

        ctx.frame = 30;
        {
            let primary = weapon_mut(list, firer, 0);
            primary.status = WeaponStatus::ReloadingClip;
            primary.when_last_reload_started = 1;
            primary.when_we_can_fire_again = 100_000;
        }
        {
            let secondary = weapon_mut(list, firer, 1);
            secondary.status = WeaponStatus::BetweenFiringShots;
            secondary.when_last_reload_started = 2;
            secondary.when_we_can_fire_again = 100_000;
        }
        {
            let tertiary = weapon_mut(list, firer, 2);
            tertiary.status = WeaponStatus::ReadyToFire;
            tertiary.when_last_reload_started = 3;
            tertiary.when_we_can_fire_again = 100_000;
        }
        let before = ctx.random.state();
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        assert_eq!(ctx.random.state(), before, "no random delays here");

        // Each slot that needed an update shares its frame with the whole
        // set, so the last slot's own clip reload is what all three end with.
        for slot in 0..3 {
            let gun = weapon(list, firer, slot);
            assert_eq!(gun.status, WeaponStatus::ReloadingClip);
            assert_eq!(gun.when_last_reload_started, 30);
            assert_eq!(gun.when_we_can_fire_again, 30 + expected);
        }
    });
}

#[test]
fn an_unchanged_condition_bit_does_not_rescan() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Reloader", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        load_and_fire(list, ctx, firer, target);

        let key = weapon(list, firer, 0).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        let expected = (template.clip_reload_time as f32 / 2.0).floor() as u32;

        ctx.frame = 10;
        {
            let gun = weapon_mut(list, firer, 0);
            gun.status = WeaponStatus::ReloadingClip;
            gun.when_last_reload_started = 0;
            gun.when_we_can_fire_again = 10_000;
        }
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        ctx.frame = 20;
        let before = ctx.random.state();
        set_weapon_bonus_condition(list, ctx, firer, VETERAN, true).unwrap();
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.when_last_reload_started, 10);
        assert_eq!(gun.when_we_can_fire_again, 10 + expected);
        assert_eq!(ctx.random.state(), before);
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & VETERAN,
            VETERAN
        );
    });
}

#[test]
fn releasing_a_weapon_lock_follows_retail() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let object = spawn(list, ctx, b"Reloader", team);
        list.objects[object].weapon_set.current = 2;

        // A temporary release clears a temporary lock, and leaves the
        // selected slot alone.
        list.objects[object].weapon_set.lock = WeaponLock::Temporarily;
        release_weapon_lock(list, object, WeaponLock::Temporarily);
        assert_eq!(list.objects[object].weapon_set.lock, WeaponLock::NotLocked);
        assert_eq!(list.objects[object].weapon_set.current, 2);

        // A temporary release leaves a permanent lock.
        list.objects[object].weapon_set.lock = WeaponLock::Permanently;
        release_weapon_lock(list, object, WeaponLock::Temporarily);
        assert_eq!(
            list.objects[object].weapon_set.lock,
            WeaponLock::Permanently
        );

        // A permanent release clears either kind.
        release_weapon_lock(list, object, WeaponLock::Permanently);
        assert_eq!(list.objects[object].weapon_set.lock, WeaponLock::NotLocked);
        list.objects[object].weapon_set.lock = WeaponLock::Temporarily;
        release_weapon_lock(list, object, WeaponLock::Permanently);
        assert_eq!(list.objects[object].weapon_set.lock, WeaponLock::NotLocked);

        // Releasing nothing is the original's debug crash and no change.
        list.objects[object].weapon_set.lock = WeaponLock::Permanently;
        release_weapon_lock(list, object, WeaponLock::NotLocked);
        assert_eq!(
            list.objects[object].weapon_set.lock,
            WeaponLock::Permanently
        );
        assert_eq!(list.objects[object].weapon_set.current, 2);
    });
}

/// `WEAPONBONUSCONDITION_CONTINUOUS_FIRE_MEAN` and `_FAST`.
const CONTINUOUS_FIRE_MEAN: u32 = 1 << 2;
const CONTINUOUS_FIRE_FAST: u32 = 1 << 3;
/// `WEAPONBONUSCONDITION_TARGET_FAERIE_FIRE`.
const TARGET_FAERIE_FIRE: u32 = 1 << 22;

#[test]
fn consecutive_shots_raise_mean_then_fast_and_the_coast_cools_down() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Tracker", team);
        let target = spawn(list, ctx, b"TargetDummy", team);

        // Two shots are needed for mean and four for fast; the third and
        // fifth shots cross the original's strict `>` thresholds.
        for shot in 1..=5 {
            if shot > 1 {
                ctx.frame = weapon(list, firer, 0).when_we_can_fire_again;
            }
            fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();
            let condition = list.objects[firer].weapon_bonus_condition;
            let tracker = &list.objects[firer].weapon_set.firing_tracker;
            assert_eq!(tracker.consecutive_shots, shot);
            assert_eq!(tracker.victim, list.objects[target].id);
            match shot {
                1 | 2 => assert_eq!(condition & (CONTINUOUS_FIRE_MEAN | CONTINUOUS_FIRE_FAST), 0),
                3 | 4 => assert_eq!(condition & CONTINUOUS_FIRE_MEAN, CONTINUOUS_FIRE_MEAN),
                _ => {
                    assert_eq!(condition & CONTINUOUS_FIRE_MEAN, 0);
                    assert_eq!(condition & CONTINUOUS_FIRE_FAST, CONTINUOUS_FIRE_FAST);
                }
            }
        }

        // The next shot frame plus the 30-frame coast (1000 ms) is the
        // cooldown; it takes two updates to clear mean/fast and the timer.
        let cooldown = list.objects[firer]
            .weapon_set
            .firing_tracker
            .frame_to_start_cooldown;
        assert_eq!(cooldown, weapon(list, firer, 0).when_we_can_fire_again + 30);

        ctx.frame = cooldown;
        assert_eq!(firing_tracker::update(list, ctx, firer).unwrap(), 1);
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & CONTINUOUS_FIRE_FAST,
            CONTINUOUS_FIRE_FAST
        );

        ctx.frame = cooldown + 1;
        assert_eq!(
            firing_tracker::update(list, ctx, firer).unwrap(),
            30,
            "the first cooldown clears the conditions and starts a new wait"
        );
        let tracker = &list.objects[firer].weapon_set.firing_tracker;
        assert_eq!(
            list.objects[firer].weapon_bonus_condition
                & (CONTINUOUS_FIRE_MEAN | CONTINUOUS_FIRE_FAST),
            0
        );
        assert_eq!(tracker.consecutive_shots, 0);
        assert_eq!(tracker.victim, 0);
        assert_eq!(tracker.frame_to_start_cooldown, cooldown + 31);

        // The second pass finds no condition and clears the coast timer.
        ctx.frame = cooldown + 32;
        assert_eq!(firing_tracker::update(list, ctx, firer).unwrap(), 30);
        assert_eq!(
            list.objects[firer]
                .weapon_set
                .firing_tracker
                .frame_to_start_cooldown,
            0
        );
    });
}

#[test]
fn switching_targets_inside_the_coast_keeps_the_streak() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Tracker", team);
        let first = spawn(list, ctx, b"TargetDummy", team);
        let second = spawn(list, ctx, b"TargetDummy", team);

        fire_weapon_at_object(list, ctx, firer, 0, first).unwrap();
        ctx.frame = weapon(list, firer, 0).when_we_can_fire_again;
        fire_weapon_at_object(list, ctx, firer, 0, second).unwrap();
        let tracker = &list.objects[firer].weapon_set.firing_tracker;
        assert_eq!(tracker.consecutive_shots, 2);
        assert_eq!(tracker.victim, list.objects[second].id);

        // Past the coast a new victim starts over at one.
        ctx.frame = tracker.frame_to_start_cooldown;
        fire_weapon_at_object(list, ctx, firer, 0, first).unwrap();
        let tracker = &list.objects[firer].weapon_set.firing_tracker;
        assert_eq!(tracker.consecutive_shots, 1);
        assert_eq!(tracker.victim, list.objects[first].id);
    });
}

#[test]
fn a_burning_target_sets_and_clears_target_faerie_fire() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Tracker", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        let burning = status_bit("FAERIE_FIRE");

        list.objects[target].status |= burning;
        fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & TARGET_FAERIE_FIRE,
            TARGET_FAERIE_FIRE
        );

        list.objects[target].status &= !burning;
        ctx.frame = weapon(list, firer, 0).when_we_can_fire_again;
        fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & TARGET_FAERIE_FIRE,
            0
        );
    });
}

/// `FiringTracker::shotFired` sets TARGET_FAERIE_FIRE before it reads
/// `weaponFired->getPossibleNextShotFrame()`, and the bonus change has
/// already re-timed the weapon (`Weapon::onWeaponBonusChange`), so the
/// coast starts from the faster next shot (reference/ea-FiringTracker.cpp:
/// 89-132). In ShockWave oracle replay s1-homeland-ffa4 a laser Paladin's
/// first shot at a burning target put its cooldown two frames earlier.
#[test]
fn the_coast_starts_from_the_shot_retimed_by_target_faerie_fire() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"FaerieTracker", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        list.objects[target].status |= status_bit("FAERIE_FIRE");

        fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & TARGET_FAERIE_FIRE,
            TARGET_FAERIE_FIRE
        );
        // 4 frames halved by the 200% rate of fire.
        assert_eq!(weapon(list, firer, 0).when_we_can_fire_again, 2);
        assert_eq!(
            list.objects[firer]
                .weapon_set
                .firing_tracker
                .frame_to_start_cooldown,
            2 + 3
        );
    });
}

#[test]
fn an_idle_weapon_reloads_at_auto_reload_when_idle() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Tracker", team);
        let target = spawn(list, ctx, b"TargetDummy", team);

        fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();
        assert_eq!(weapon(list, firer, 0).ammo_in_clip, 3);
        let reload_frame = list.objects[firer]
            .weapon_set
            .firing_tracker
            .frame_to_force_reload;
        assert_eq!(reload_frame, 30, "1000 ms is 30 logic frames");

        ctx.frame = reload_frame;
        firing_tracker::update(list, ctx, firer).unwrap();
        let gun = weapon(list, firer, 0);
        assert_eq!(gun.ammo_in_clip, 4);
        assert_eq!(gun.when_last_reload_started, reload_frame);
        assert_eq!(gun.when_we_can_fire_again, reload_frame);
        assert_eq!(
            list.objects[firer]
                .weapon_set
                .firing_tracker
                .frame_to_force_reload,
            0
        );
    });
}

#[test]
fn the_helper_frame_wakes_the_firing_tracker_for_its_cooldown() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Tracker", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        for shot in 1..=3 {
            if shot > 1 {
                ctx.frame = weapon(list, firer, 0).when_we_can_fire_again;
            }
            fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();
        }
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & CONTINUOUS_FIRE_MEAN,
            CONTINUOUS_FIRE_MEAN
        );
        let cooldown = list.objects[firer]
            .weapon_set
            .firing_tracker
            .frame_to_start_cooldown;
        ctx.frame = cooldown + 1;
        iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        assert_eq!(
            list.objects[firer].weapon_bonus_condition
                & (CONTINUOUS_FIRE_MEAN | CONTINUOUS_FIRE_FAST),
            0
        );
        assert_eq!(
            list.objects[firer]
                .weapon_set
                .firing_tracker
                .consecutive_shots,
            0
        );
    });
}

#[test]
fn veterancy_replaces_each_weapon_condition_in_level_order() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let firer = spawn(list, ctx, b"Reloader", team);
        let target = spawn(list, ctx, b"TargetDummy", team);
        fire_weapon_at_object(list, ctx, firer, 0, target).unwrap();

        let key = weapon(list, firer, 0).template;
        let template = ctx.weapons.get(key).expect("a weapon's template");
        let clip_reload = template.clip_reload_time;
        assert_eq!(clip_reload, 31);

        ctx.frame = 10;
        {
            let gun = weapon_mut(list, firer, 0);
            gun.status = WeaponStatus::ReloadingClip;
            gun.when_last_reload_started = 0;
            gun.when_we_can_fire_again = 100_000;
        }
        iron_dunes_logic::object::set_veterancy_level(list, firer, 1, ctx).unwrap();
        let gun = weapon(list, firer, 0);
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & (1 << 9),
            1 << 9
        );
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & ((1 << 10) | (1 << 11)),
            0
        );
        assert_eq!(gun.when_last_reload_started, 10);
        assert_eq!(gun.when_we_can_fire_again, 10 + 15);

        // The level's condition is set before the older one is cleared, so
        // the elite 400% rescan is the one that survives.
        ctx.frame = 20;
        iron_dunes_logic::object::set_veterancy_level(list, firer, 2, ctx).unwrap();
        let gun = weapon(list, firer, 0);
        assert_eq!(list.objects[firer].weapon_bonus_condition & (1 << 9), 0);
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & (1 << 10),
            1 << 10
        );
        assert_eq!(gun.when_last_reload_started, 20);
        assert_eq!(gun.when_we_can_fire_again, 20 + 7);

        // Hero has no extra bonus here, so the cleared elite's full delay
        // is the final value. Keep the clip reloading past the level-2
        // frame, or `getStatus` would have made it ready by now.
        ctx.frame = 30;
        {
            let gun = weapon_mut(list, firer, 0);
            gun.status = WeaponStatus::ReloadingClip;
            gun.when_we_can_fire_again = 100_000;
        }
        iron_dunes_logic::object::set_veterancy_level(list, firer, 3, ctx).unwrap();
        let gun = weapon(list, firer, 0);
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & ((1 << 9) | (1 << 10)),
            0
        );
        assert_eq!(
            list.objects[firer].weapon_bonus_condition & (1 << 11),
            1 << 11
        );
        assert_eq!(gun.when_last_reload_started, 30);
        assert_eq!(gun.when_we_can_fire_again, 30 + clip_reload);
    });
}

/// `privateFireWeapon` empties the clip after the shot and calls
/// `reloadAmmo`, which computes its own bonus: a kill that promoted the
/// shooter shortens the reload it starts (replay 18-13-02 frame 5749).
#[test]
fn a_promoting_kill_reloads_with_the_new_rate_of_fire() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let enemy = ctx.players.players[2].default_team.unwrap();
        let firer = spawn(list, ctx, b"Promoter", team);
        let target = spawn(list, ctx, b"Fodder", enemy);
        ctx.frame = 10;
        load_and_fire(list, ctx, firer, target);

        assert_eq!(list.objects[firer].veterancy_level, 1, "the kill promotes");
        let gun = weapon(list, firer, 0);
        let template = ctx.weapons.get(gun.template).expect("a weapon's template");
        assert_eq!(template.clip_reload_time, 31);
        assert_eq!(gun.status, WeaponStatus::ReloadingClip);
        assert_eq!(gun.when_last_reload_started, 10);
        // floor(31 / 2), not the 31 frames the pre-shot bonus gives.
        assert_eq!(gun.when_we_can_fire_again, 10 + 15);
    });
}
