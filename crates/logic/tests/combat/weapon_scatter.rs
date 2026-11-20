//! `Weapon::m_scatterTargetsUnused` and the `ScatterTarget` /
//! `ScatterTargetScalar` pattern (Weapon.cpp `privateFireWeapon`,
//! `rebuildScatterTargets` and `parseScatterTarget`).
//!
//! The stock Zero Hour weapons' values (`ComancheRocketPodWeapon` and
//! `ScudStormWeapon`); their projectile is left out, pre-attack timing is
//! omitted and the Comanche's `WeaponSpeed` is raised so a shot lands at once
//! and the pattern is what the test observes. Both stock weapons set
//! `AutoReloadsClip = Yes`, so each has a second definition with
//! `AutoReloadsClip = NO` (the one deliberate change) where the empty clip and
//! the later `loadAmmoNow` rebuild are observed; the stock auto-reloading
//! definitions check the rebuild on the shot that empties the clip.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponStatus;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
Weapon ComancheRocketPodWeapon
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  SecondaryDamage = 10.0
  SecondaryDamageRadius = 40.0
  ScatterTargetScalar = 50
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
  ScatterTarget = X:-0.333 Y:-0.800
  ScatterTarget = X:-0.600 Y:-0.1333
  ScatterTarget = X:-0.567 Y: 0.433
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
  ScatterTarget = X:-0.333 Y:-0.800
  ScatterTarget = X:-0.600 Y:-0.1333
  ScatterTarget = X:-0.567 Y: 0.433
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  AttackRange = 200.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS
  DelayBetweenShots = 200
  ClipSize = 20
  AutoReloadsClip = Yes
  ClipReloadTime = 30000
End
Weapon ComancheRocketPodWeaponNoAutoReload
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  SecondaryDamage = 10.0
  SecondaryDamageRadius = 40.0
  ScatterTargetScalar = 50
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
  ScatterTarget = X:-0.333 Y:-0.800
  ScatterTarget = X:-0.600 Y:-0.1333
  ScatterTarget = X:-0.567 Y: 0.433
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
  ScatterTarget = X:-0.333 Y:-0.800
  ScatterTarget = X:-0.600 Y:-0.1333
  ScatterTarget = X:-0.567 Y: 0.433
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  AttackRange = 200.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS
  DelayBetweenShots = 200
  ClipSize = 20
  AutoReloadsClip = NO
  ClipReloadTime = 30000
End
Weapon ScudStormWeapon
  PrimaryDamage = 0.0
  PrimaryDamageRadius = 0.0
  SecondaryDamage = 0.0
  SecondaryDamageRadius = 0.0
  ScatterTargetScalar = 120
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
  ScatterTarget = X:-0.333 Y:-0.800
  ScatterTarget = X:-0.600 Y:-0.1333
  ScatterTarget = X:-0.567 Y: 0.433
  AttackRange = 999999.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS
  DelayBetweenShots = Min:100 Max:1000
  ClipSize = 9
  AutoReloadsClip = Yes
  ClipReloadTime = 10000
End
Weapon ScudStormWeaponNoAutoReload
  PrimaryDamage = 0.0
  PrimaryDamageRadius = 0.0
  SecondaryDamage = 0.0
  SecondaryDamageRadius = 0.0
  ScatterTargetScalar = 120
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
  ScatterTarget = X:-0.333 Y:-0.800
  ScatterTarget = X:-0.600 Y:-0.1333
  ScatterTarget = X:-0.567 Y: 0.433
  AttackRange = 999999.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS
  DelayBetweenShots = Min:100 Max:1000
  ClipSize = 9
  AutoReloadsClip = NO
  ClipReloadTime = 10000
End
Weapon PlainGun
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  SecondaryDamage = 10.0
  SecondaryDamageRadius = 40.0
  AttackRange = 200.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS
  DelayBetweenShots = 200
  ClipSize = 20
  ClipReloadTime = 30000
End
Object Comanche
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ComancheRocketPodWeapon
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object ComancheNoAuto
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ComancheRocketPodWeaponNoAutoReload
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Scud
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = FireWeaponUpdate ModuleTag_02
    Weapon = ScudStormWeapon
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object ScudNoAuto
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = FireWeaponUpdate ModuleTag_02
    Weapon = ScudStormWeaponNoAutoReload
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object PlainShooter
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY PlainGun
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
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object ToughVictim
  KindOf = STRUCTURE IMMOBILE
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

fn with_game<F>(seed: u32, f: F)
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
    let mut random = Random::new(seed);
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

fn weapon(list: &ObjectList, object: usize) -> &iron_dunes_logic::weapon::Weapon {
    let set = &list.objects[object].weapon_set;
    set.weapons[set.current].as_ref().expect("a loaded weapon")
}

fn module_weapon(list: &ObjectList, object: usize) -> &iron_dunes_logic::weapon::Weapon {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::FireWeapon { .. }))
        .expect("a FireWeaponUpdate");
    let ModuleState::FireWeapon {
        weapon: Some(weapon),
        ..
    } = &list.objects[object].modules[module].state
    else {
        unreachable!("a FireWeaponUpdate's weapon");
    };
    weapon
}

fn module_weapon_mut(
    list: &mut ObjectList,
    object: usize,
) -> &mut iron_dunes_logic::weapon::Weapon {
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
    max_shots: i32,
) {
    let module = ai_module(list, shooter);
    if let Err(error) = ai_attack_object_with_max_shots(
        list,
        ctx,
        shooter,
        module,
        victim,
        max_shots,
        CommandSource::Script,
    ) {
        assert_ne!(
            error.kind(),
            std::io::ErrorKind::Unsupported,
            "starting a scatter attack returned Unsupported: {error}"
        );
        panic!("starting the attack failed: {error}");
    }
}

fn advance_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    mut done: impl FnMut(&ObjectList) -> bool,
) {
    for _ in 0..4000 {
        if let Err(error) = update_objects(list, ctx) {
            assert_ne!(
                error.kind(),
                std::io::ErrorKind::Unsupported,
                "firing a scatter weapon returned Unsupported: {error}"
            );
            panic!("the frame update failed: {error}");
        }
        if done(list) {
            return;
        }
    }
    panic!("the weapon never reached the expected state");
}

#[test]
fn a_scatter_shot_hits_the_pattern_point_not_the_victim_object() {
    with_game(1, |list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Comanche", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"Victim", [150.0, 100.0, 0.0], theirs);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim, 1);
        assert_eq!(weapon(list, shooter).scatter_targets_unused.len(), 20);
        advance_until(list, ctx, |list| weapon(list, shooter).last_fire_frame != 0);
        // The victim is not the primary victim: it takes the secondary 10
        // rather than the primary 30.
        assert_eq!(body::health(&list.objects[victim]), 90.0);
        let weapon = weapon(list, shooter);
        assert_eq!(weapon.ammo_in_clip, 19);
        assert_eq!(weapon.scatter_targets_unused.len(), 19);
        assert!(weapon.last_fire_frame > 0 && weapon.last_fire_frame <= ctx.frame);
        let template = ctx.weapons.get(weapon.template).expect("the template");
        // Every stock pattern point is outside the primary radius.
        for target in &template.scatter_targets {
            let dx = target.x * template.scatter_target_scalar;
            let dy = target.y * template.scatter_target_scalar;
            assert!((dx * dx + dy * dy).sqrt() > template.primary_damage_radius);
        }
        // Exactly the drawn entry was replaced by the last and popped.
        let consumed: Vec<_> = (0..template.scatter_targets.len())
            .filter(|index| !weapon.scatter_targets_unused.contains(index))
            .collect();
        assert_eq!(consumed.len(), 1);
        let target = template.scatter_targets[consumed[0]];
        let dx = target.x * template.scatter_target_scalar;
        let dy = target.y * template.scatter_target_scalar;
        assert!((dx * dx + dy * dy).sqrt() <= template.secondary_damage_radius);
    });
}

#[test]
fn a_comanche_clip_that_does_not_auto_reload_uses_all_twenty_and_load_ammo_now_rebuilds_them() {
    with_game(1, |list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"ComancheNoAuto", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"ToughVictim", [150.0, 100.0, 0.0], theirs);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim, i32::MAX);
        assert_eq!(weapon(list, shooter).scatter_targets_unused.len(), 20);
        let template = ctx
            .weapons
            .get(weapon(list, shooter).template)
            .expect("the template");
        // 200 ms is six frames at the original's rate.
        assert_eq!(
            (
                template.min_delay_between_shots,
                template.max_delay_between_shots
            ),
            (6, 6)
        );

        // The first shot leaves all but its pattern entry.
        advance_until(list, ctx, |list| weapon(list, shooter).ammo_in_clip == 19);
        assert_eq!(weapon(list, shooter).scatter_targets_unused.len(), 19);

        // `ClipSize` is 20 and this clip does not auto-reload, so the last
        // shot empties both the clip and the pattern.
        advance_until(list, ctx, |list| weapon(list, shooter).ammo_in_clip == 0);
        let weapon = weapon(list, shooter);
        assert_eq!(weapon.status, WeaponStatus::OutOfAmmo);
        assert!(weapon.scatter_targets_unused.is_empty());

        // `loadAmmoNow` is the reload's rebuild (the stock weapon auto-reloads
        // rather than staying empty; see the next test).
        let key = weapon.template;
        let template = ctx.weapons.get(key).expect("the weapon's template");
        let weapon = list.objects[shooter].weapon_set.weapons[0]
            .as_mut()
            .expect("the weapon");
        weapon.load_ammo_now(template, ctx.frame, false);
        assert_eq!(weapon.ammo_in_clip, 20);
        assert_eq!(weapon.scatter_targets_unused, (0..20).collect::<Vec<_>>());
    });
}

#[test]
fn an_auto_reloaded_comanche_clip_rebuilds_its_pattern_at_once() {
    with_game(1, |list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Comanche", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"ToughVictim", [150.0, 100.0, 0.0], theirs);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim, i32::MAX);
        // The twentieth shot empties the clip; `privateFireWeapon` reloads
        // it then, rebuilding every entry before the next shot.
        advance_until(list, ctx, |list| {
            let weapon = weapon(list, shooter);
            weapon.last_fire_frame != 0 && weapon.ammo_in_clip == 20
        });
        let weapon = weapon(list, shooter);
        assert_eq!(weapon.status, WeaponStatus::ReloadingClip);
        assert_eq!(weapon.scatter_targets_unused, (0..20).collect::<Vec<_>>());
    });
}

#[test]
fn a_scud_storm_clip_that_does_not_auto_reload_uses_all_nine_and_load_ammo_now_rebuilds_them() {
    with_game(1, |list, ctx, own, _theirs| {
        // The Scud Storm fires without a victim through its
        // `FireWeaponUpdate` (`Weapon::forceFireWeapon`), which scatters
        // around the object's own position.
        let shooter = spawn(list, ctx, b"ScudNoAuto", [100.0, 100.0, 0.0], own);
        assert_eq!(module_weapon(list, shooter).scatter_targets_unused.len(), 9);
        let template = ctx
            .weapons
            .get(module_weapon(list, shooter).template)
            .expect("the template");
        // The stock file's `Min:100 Max:1000` in milliseconds is (3, 30)
        // frames, as `crates/game-data/tests/blocks.rs` also checks.
        assert_eq!(
            (
                template.min_delay_between_shots,
                template.max_delay_between_shots
            ),
            (3, 30)
        );
        advance_until(list, ctx, |list| {
            module_weapon(list, shooter).ammo_in_clip == 0
        });
        let weapon = module_weapon(list, shooter);
        assert_eq!(weapon.status, WeaponStatus::OutOfAmmo);
        assert!(weapon.scatter_targets_unused.is_empty());
        let key = weapon.template;
        let template = ctx.weapons.get(key).expect("the weapon's template");
        let weapon = module_weapon_mut(list, shooter);
        weapon.load_ammo_now(template, ctx.frame, false);
        assert_eq!(weapon.ammo_in_clip, 9);
        assert_eq!(weapon.scatter_targets_unused, (0..9).collect::<Vec<_>>());
    });
}

#[test]
fn an_auto_reloaded_scud_storm_clip_rebuilds_its_pattern_at_once() {
    with_game(1, |list, ctx, own, _theirs| {
        // The stock Scud Storm weapon auto-reloads, so the ninth shot both
        // empties and reloads its clip, rebuilding all nine entries.
        let shooter = spawn(list, ctx, b"Scud", [100.0, 100.0, 0.0], own);
        assert_eq!(module_weapon(list, shooter).scatter_targets_unused.len(), 9);
        advance_until(list, ctx, |list| {
            let weapon = module_weapon(list, shooter);
            weapon.last_fire_frame != 0 && weapon.ammo_in_clip == 9
        });
        let weapon = module_weapon(list, shooter);
        assert_eq!(weapon.status, WeaponStatus::ReloadingClip);
        assert_eq!(weapon.scatter_targets_unused, (0..9).collect::<Vec<_>>());
    });
}

#[test]
fn load_ammo_now_leaves_a_full_clip_alone_unless_its_reload_is_shared() {
    with_game(1, |list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Comanche", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"ToughVictim", [150.0, 100.0, 0.0], theirs);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        // The attack loads the weapon set, as the original's is loaded lazily.
        start_attack(list, ctx, shooter, victim, 0);
        let key = weapon(list, shooter).template;
        let template = ctx.weapons.get(key).expect("the template");
        let weapon = list.objects[shooter].weapon_set.weapons[0]
            .as_mut()
            .expect("the weapon");
        // A freshly loaded weapon is full; `reloadWithBonus` does not restart
        // its reload delay or rebuild the pattern.
        let reload_frame = weapon.when_we_can_fire_again;
        let reload_started = weapon.when_last_reload_started;
        assert_eq!(weapon.ammo_in_clip, template.clip_size);
        // Make the pattern observably partial while the clip is full.
        weapon.scatter_targets_unused.pop();
        let partial = weapon.scatter_targets_unused.clone();
        weapon.load_ammo_now(template, 500, false);
        assert_eq!(weapon.ammo_in_clip, template.clip_size);
        assert_eq!(weapon.when_last_reload_started, reload_started);
        assert_eq!(weapon.when_we_can_fire_again, reload_frame);
        assert_eq!(weapon.scatter_targets_unused, partial);
        // A source that shares its reload time does restart it and rebuild.
        weapon.load_ammo_now(template, 500, true);
        assert_eq!(weapon.ammo_in_clip, template.clip_size);
        assert_eq!(weapon.when_last_reload_started, 500);
        assert_eq!(weapon.when_we_can_fire_again, 500);
        assert_eq!(
            weapon.scatter_targets_unused,
            (0..template.scatter_targets.len()).collect::<Vec<_>>()
        );
    });
}

#[test]
fn a_weapon_without_scatter_targets_still_hits_the_victim_object() {
    with_game(1, |list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"PlainShooter", [100.0, 100.0, 0.0], own);
        let victim = spawn(list, ctx, b"Victim", [150.0, 100.0, 0.0], theirs);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        start_attack(list, ctx, shooter, victim, 1);
        assert!(weapon(list, shooter).scatter_targets_unused.is_empty());
        advance_until(list, ctx, |list| weapon(list, shooter).ammo_in_clip == 19);
        // The object is the primary victim, so it takes the primary 30.
        assert_eq!(body::health(&list.objects[victim]), 70.0);
    });
}
