// FireWeaponUpdate, a weapon's shots, and the damage they deal.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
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
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        special_powers: &data.special_powers,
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
