// FireWeaponUpdate, a weapon's shots, and the damage they deal.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::flammable::FlammabilityStatus;
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Weapon Blast
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 30.0
  SecondaryDamage = 5.0
  SecondaryDamageRadius = 80.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
End
Object Firer
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = FireWeaponUpdate ModuleTag_02
    Weapon = Blast
  End
End
Object Victim
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
Object Frail
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 5.0
  End
  Behavior = DestroyDie ModuleTag_02
  End
End
Weapon Big
  PrimaryDamage = 60.0
  PrimaryDamageRadius = 30.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
End
Weapon Small
  PrimaryDamage = 1.0
  PrimaryDamageRadius = 10.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
End
Object BigFirer
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = FireWeaponUpdate ModuleTag_02
    Weapon = Big
  End
End
Object Mine
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_02
    DetonationWeapon = Small
    NumVirtualMines = 2
  End
End
Object Vengeful
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 5.0
  End
  Behavior = FireWeaponWhenDeadBehavior ModuleTag_02
    DeathWeapon = Small
    StartsActive = Yes
  End
End
Object Leaker
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = FireWeaponWhenDamagedBehavior ModuleTag_02
    StartsActive = Yes
    ContinuousWeaponDamaged = Small
    ReactionWeaponPristine = Small
    ReactionWeaponDamaged = Small
    DamageAmount = 10.0
  End
End
Weapon Torch
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 30.0
  DamageType = FLAME
  DeathType = BURNED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
End
Object Torcher
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = FireWeaponUpdate ModuleTag_02
    Weapon = Torch
  End
End
Object Oily
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = FlammableUpdate ModuleTag_02
    FlameDamageLimit = 20.0
    AflameDuration = 500
    AflameDamageDelay = 200
    AflameDamageAmount = 5
    BurnedDelay = 300
  End
End
Object Sinker
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 5.0
  End
  Behavior = SlowDeathBehavior ModuleTag_02
    DestructionDelay = 300
    SinkRate = 30.0
  End
End
Object HeldFlung
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 5.0
  End
  Behavior = SlowDeathBehavior ModuleTag_02
    DestructionDelay = 300
    FlingForce = 10.0
    FlingPitch = 45
  End
  Behavior = SlavedUpdate ModuleTag_03
  End
  Behavior = PhysicsBehavior ModuleTag_04
    Mass = 1.0
  End
End
Weapon Venom
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 30.0
  DamageType = POISON
  DeathType = POISONED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
End
Object Poisoner
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = FireWeaponUpdate ModuleTag_02
    Weapon = Venom
  End
End
Object Infected
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PoisonedBehavior ModuleTag_02
    PoisonDamageInterval = 200
    PoisonDuration = 500
  End
End
";

#[test]
fn a_fire_weapon_update_hurts_those_around_it_between_its_shots() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let firer = data.things.find_index(b"Firer").unwrap();
    let victim = data.things.find_index(b"Victim").unwrap();
    let firer = new_object(&mut list, &mut ctx, firer, None, 0).unwrap();
    let near = new_object(&mut list, &mut ctx, victim, None, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, victim, None, 0).unwrap();
    let beyond = new_object(&mut list, &mut ctx, victim, None, 0).unwrap();
    let frail = data.things.find_index(b"Frail").unwrap();
    let frail = new_object(&mut list, &mut ctx, frail, None, 0).unwrap();
    list.objects[firer].position = [100.0, 100.0, 0.0];
    list.objects[near].position = [120.0, 100.0, 0.0];
    list.objects[far].position = [100.0, 150.0, 0.0];
    list.objects[beyond].position = [100.0, 190.0, 0.0];
    list.objects[frail].position = [80.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();

    let healths =
        |list: &ObjectList| [firer, near, far, beyond].map(|o| body::health(&list.objects[o]));
    // Made on frame 0, it first updates on frame 1.
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(healths(&list), [100.0; 4]);
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(healths(&list), [100.0, 90.0, 95.0, 100.0]);
    // The blast kills what it can, whose die module destroys it.
    assert!(!list.is_live(frail));
    let module = list.objects[firer]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::FireWeapon { .. }))
        .unwrap();
    let ModuleState::FireWeapon {
        weapon: Some(weapon),
        ..
    } = &list.objects[firer].modules[module].state
    else {
        unreachable!();
    };
    // 100 milliseconds is three frames, and its clip has no end.
    assert_eq!(weapon.when_we_can_fire_again, 4);
    assert_eq!(weapon.ammo_in_clip, i32::MAX - 1);
    for _ in 1..3 {
        frame::update_objects(&mut list, &mut ctx).unwrap();
        assert_eq!(healths(&list), [100.0, 90.0, 95.0, 100.0]);
    }
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(healths(&list), [100.0, 80.0, 90.0, 100.0]);
    // The attacked player remembers who attacked it, and when.
    assert!(ctx
        .players
        .players
        .iter()
        .any(|player| !player.attacked_by.is_empty() && player.attacked_frame == 4));
}

#[test]
fn poison_doses_again_until_it_runs_out() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let poisoner = data.things.find_index(b"Poisoner").unwrap();
    let infected = data.things.find_index(b"Infected").unwrap();
    let poisoner = new_object(&mut list, &mut ctx, poisoner, None, 0).unwrap();
    let infected = new_object(&mut list, &mut ctx, infected, None, 0).unwrap();
    list.objects[poisoner].position = [100.0, 100.0, 0.0];
    list.objects[infected].position = [120.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();

    // Hit on frame 1, it takes the dose every 6 frames for 15 frames: on
    // frames 7 and 13, and the poison ends on frame 16.
    let mut healths = Vec::new();
    for _ in 0..30 {
        frame::update_objects(&mut list, &mut ctx).unwrap();
        healths.push(body::health(&list.objects[infected]));
    }
    let expected = |frame: usize| match frame {
        0 => 100.0,
        1..=6 => 90.0,
        7..=12 => 80.0,
        _ => 70.0,
    };
    assert_eq!(healths, (0..30).map(expected).collect::<Vec<_>>());
    assert!(list.objects[infected].modules.iter().any(|m| matches!(
        m.state,
        ModuleState::Poisoned(state) if state.overall_stop_frame == 0 && state.damage_amount == 0.0
    )));
}

#[test]
fn a_slow_death_sinks_until_it_is_destroyed() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let firer = data.things.find_index(b"Firer").unwrap();
    let sinker = data.things.find_index(b"Sinker").unwrap();
    let firer = new_object(&mut list, &mut ctx, firer, None, 0).unwrap();
    let sinker = new_object(&mut list, &mut ctx, sinker, None, 0).unwrap();
    list.objects[firer].position = [100.0, 100.0, 0.0];
    list.objects[sinker].position = [120.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();

    // Hit on frame 1, it lasts 9 frames, sinking a unit a frame.
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert!(!list.objects[sinker].effectively_dead);
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert!(list.objects[sinker].effectively_dead);
    for _ in 2..10 {
        frame::update_objects(&mut list, &mut ctx).unwrap();
        assert!(list.is_live(sinker));
        assert!(list.objects[sinker].position[2] < 0.0);
    }
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert!(!list.is_live(sinker));
}

#[test]
fn a_held_slave_is_set_free_to_be_flung_by_its_slow_death() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let firer = data.things.find_index(b"Firer").unwrap();
    let sinker = data.things.find_index(b"HeldFlung").unwrap();
    let firer = new_object(&mut list, &mut ctx, firer, None, 0).unwrap();
    let sinker = new_object(&mut list, &mut ctx, sinker, None, 0).unwrap();
    list.objects[firer].position = [100.0, 100.0, 0.0];
    list.objects[sinker].position = [120.0, 100.0, 0.0];
    let held = 1 << iron_dunes_data::module::DISABLED_HELD;
    list.objects[sinker].disabled_mask |= held;
    list.objects[sinker].disabled_till_frame[iron_dunes_data::module::DISABLED_HELD] = 0x3fff_ffff;
    partition::update(&mut list, &mut ctx).unwrap();

    // Hit on frame 1, it is set free and leaves the ground.
    frame::update_objects(&mut list, &mut ctx).unwrap();
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert!(list.objects[sinker].effectively_dead);
    assert_eq!(list.objects[sinker].disabled_mask & held, 0);
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert!(
        list.objects[sinker].position[2] > 1.0,
        "{:?}",
        list.objects[sinker].position
    );
}

#[test]
fn a_hurt_mine_detonates_and_a_dying_object_fires_its_weapon() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let firer = data.things.find_index(b"BigFirer").unwrap();
    let mine = data.things.find_index(b"Mine").unwrap();
    let vengeful = data.things.find_index(b"Vengeful").unwrap();
    let victim = data.things.find_index(b"Victim").unwrap();
    let firer = new_object(&mut list, &mut ctx, firer, None, 0).unwrap();
    let mine = new_object(&mut list, &mut ctx, mine, None, 0).unwrap();
    let near_mine = new_object(&mut list, &mut ctx, victim, None, 0).unwrap();
    let vengeful = new_object(&mut list, &mut ctx, vengeful, None, 0).unwrap();
    let near_vengeful = new_object(&mut list, &mut ctx, victim, None, 0).unwrap();
    list.objects[firer].position = [100.0, 100.0, 0.0];
    list.objects[mine].position = [125.0, 100.0, 0.0];
    list.objects[near_mine].position = [135.0, 100.0, 0.0];
    list.objects[vengeful].position = [75.0, 100.0, 0.0];
    list.objects[near_vengeful].position = [65.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();

    frame::update_objects(&mut list, &mut ctx).unwrap();
    frame::update_objects(&mut list, &mut ctx).unwrap();
    // 60 of the mine's 100 health leaves one of its two virtual mines to
    // match, and the other goes off, hitting only what is near it.
    assert_eq!(body::health(&list.objects[mine]), 40.0);
    assert_eq!(body::health(&list.objects[near_mine]), 99.0);
    let state = list.objects[mine]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Minefield(state) => Some(state),
            _ => None,
        })
        .unwrap();
    assert_eq!(state.virtual_mines_remaining, 1);
    assert!(!state.ignore_damage);
    // Killed, it fired its weapon where it stood.
    assert!(list.objects[vengeful].effectively_dead);
    assert_eq!(body::health(&list.objects[near_vengeful]), 99.0);
}

#[test]
fn a_damaged_object_fires_its_reaction_and_continuous_weapons() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let leaker = data.things.find_index(b"Leaker").unwrap();
    let firer = data.things.find_index(b"BigFirer").unwrap();
    let victim = data.things.find_index(b"Victim").unwrap();
    let leaker = new_object(&mut list, &mut ctx, leaker, None, 0).unwrap();
    let near = new_object(&mut list, &mut ctx, victim, None, 0).unwrap();
    let firer = new_object(&mut list, &mut ctx, firer, None, 0).unwrap();
    list.objects[leaker].position = [100.0, 100.0, 0.0];
    list.objects[near].position = [90.0, 100.0, 0.0];
    list.objects[firer].position = [125.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();

    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(body::health(&list.objects[near]), 100.0);
    // A pristine body has no continuous weapon, so the leak waits for the
    // shot. Then, 60 damage is more than half of it, so it is damaged: the
    // damaged reaction goes off at once, and the continuous weapon follows.
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert!(body::health(&list.objects[near]) < 100.0);
    let hurt = body::health(&list.objects[near]);
    for _ in 0..4 {
        frame::update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(body::health(&list.objects[near]) < hurt);
}

#[test]
fn flame_damage_sets_a_flammable_object_alight_until_it_is_burned() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let torcher = data.things.find_index(b"Torcher").unwrap();
    let oily = data.things.find_index(b"Oily").unwrap();
    let torcher = new_object(&mut list, &mut ctx, torcher, None, 0).unwrap();
    let oily = new_object(&mut list, &mut ctx, oily, None, 0).unwrap();
    list.objects[torcher].position = [100.0, 100.0, 0.0];
    list.objects[oily].position = [120.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();

    let flammable = |list: &ObjectList| {
        list.objects[oily]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::Flammable(state) => Some(state),
                _ => None,
            })
            .unwrap()
    };
    let mut healths = Vec::new();
    for _ in 0..25 {
        frame::update_objects(&mut list, &mut ctx).unwrap();
        healths.push(body::health(&list.objects[oily]));
    }
    // Lit on frame 1, it is hurt on frames 7 and 13, and out on frame 16.
    let expected = |frame: usize| match frame {
        0 => 100.0,
        1..=6 => 70.0,
        7..=12 => 65.0,
        _ => 60.0,
    };
    assert_eq!(healths, (0..25).map(expected).collect::<Vec<_>>());
    assert_eq!(flammable(&list).status, FlammabilityStatus::Burned);
}
