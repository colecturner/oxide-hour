// `FireWeaponCollide`'s missing, assisting and self-reloading weapons, and
// `SabotageFakeBuildingCrateCollide`'s effect: a fake building takes its own
// maximum health in unresistable, detonated damage from the saboteur.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::art::ArtLibrary;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponLock;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon NoOpWeapon
  PrimaryDamage = 0.0
  AttackRange = 100
  WeaponSpeed = 99999.0
  ClipSize = 1
  AutoReloadsClip = No
End
Weapon ReloadTreeWeapon
  PrimaryDamage = 5.0
  PrimaryDamageRadius = 2.0
  AttackRange = 100
  DamageType = FLAME
  DeathType = BURNED
  WeaponSpeed = 99999.0
  ClipSize = 1
  AutoReloadsClip = Yes
  ClipReloadTime = 1000
End
Weapon BarrelReloadWeapon
  PrimaryDamage = 1.0
  AttackRange = 100
  WeaponSpeed = 99999.0
  ClipSize = 1
  AutoReloadsClip = Yes
  ClipReloadTime = 1000
  ShotsPerBarrel = 2
End
Weapon AssistCollideWeapon
  PrimaryDamage = 0.0
  AttackRange = 100
  WeaponSpeed = 99999.0
  ClipSize = 1
  AutoReloadsClip = No
  RequestAssistRange = 150.0
End
Weapon AssistGun
  PrimaryDamage = 7.0
  AttackRange = 200
  WeaponSpeed = 99999.0
End
Locomotor TestLegs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = FOUR_WHEELS
End
Object NoWeaponTree
  KindOf = IMMOBILE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = FireWeaponCollide ModuleTag_Fire
  End
End
Object ReloadingTree
  KindOf = IMMOBILE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = FireWeaponCollide ModuleTag_Fire
    CollideWeapon = ReloadTreeWeapon
  End
End
Object BarrelTank
  KindOf = IMMOBILE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = BARRELTANK
      WeaponFireFXBone = PRIMARY FIREPOINT
    End
  End
  Behavior = FireWeaponCollide ModuleTag_Fire
    CollideWeapon = BarrelReloadWeapon
  End
End
Object AssistTree
  KindOf = VEHICLE
  VisionRange = 200
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  WeaponSet
    Weapon = PRIMARY AssistGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = No
  End
  Behavior = AssistedTargetingUpdate ModuleTag_Assist
    AssistingClipSize = 1
    AssistingWeaponSlot = PRIMARY
  End
  Behavior = FireWeaponCollide ModuleTag_Fire
    CollideWeapon = AssistCollideWeapon
  End
  Locomotor = SET_NORMAL TestLegs
End
Object TreeEnemy
  KindOf = VEHICLE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object Saboteur
  KindOf = INFANTRY
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1
  GeometryMinorRadius = 1
  GeometryHeight = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SabotageFakeBuildingCrateCollide ModuleTag_Crate
    BuildingPickup = Yes
  End
End
Object FakeBuilding
  KindOf = STRUCTURE FS_FAKE
  VisionRange = 0
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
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

/// A game with a flat 200 by 200 map, so the partition and the weapon's
/// range queries see the objects.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    with_game_art(None, f);
}

fn with_game_art<F>(art: Option<RefCell<ArtLibrary>>, f: F)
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
        art: art.as_ref(),
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

/// A collider of `name` at 100,100 and `Player_1`'s enemy at 103,100, their
/// radius-5 spheres overlapping by 7.
fn tree_and_enemy(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let tree_template = ctx.things.find_index(name).expect("a tree template");
    let enemy_template = ctx.things.find_index(b"TreeEnemy").expect("the enemy");
    let enemy_team = ctx.players.players[1].default_team;
    // The enemy first: the dirty list is a stack, so the tree's cells are
    // updated before the enemy looks in them. An immobile tree never scans.
    let enemy = new_object(list, ctx, enemy_template, enemy_team, 0).unwrap();
    let tree = new_object(list, ctx, tree_template, None, 0).unwrap();
    list.objects[tree].position = [100.0, 100.0, 0.0];
    list.objects[enemy].position = [103.0, 100.0, 0.0];
    enemy
}

#[test]
fn a_fire_weapon_collide_without_a_collide_weapon_fires_nothing() {
    with_game(|list, ctx| {
        let enemy = tree_and_enemy(list, ctx, b"NoWeaponTree");
        for _ in 0..3 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(body::health(&list.objects[enemy]), 100.0);
    });
}

#[test]
fn a_self_reloading_one_shot_waits_for_its_reload_between_collisions() {
    with_game(|list, ctx| {
        let enemy = tree_and_enemy(list, ctx, b"ReloadingTree");
        // Frame 0 fires; the clip's 1000ms reload is 30 frames.
        frame::update_objects(list, ctx).unwrap();
        assert_eq!(body::health(&list.objects[enemy]), 95.0);
        for _ in 0..29 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(body::health(&list.objects[enemy]), 95.0);
        frame::update_objects(list, ctx).unwrap();
        assert_eq!(body::health(&list.objects[enemy]), 90.0);
        for _ in 0..30 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(body::health(&list.objects[enemy]), 85.0);
    });
}

#[test]
fn a_collision_weapon_requests_assistance_from_a_ready_kindred_object() {
    with_game(|list, ctx| {
        // The collider and its helper share a template; the helper is within
        // RequestAssistRange and its current weapon is ready.
        ctx.players.players[1].set_player_relationship(0, Relationship::Enemies);
        let tree_template = ctx
            .things
            .find_index(b"AssistTree")
            .expect("an assist tree");
        let enemy_template = ctx.things.find_index(b"TreeEnemy").expect("the enemy");
        let team = ctx.players.players[1].default_team;
        let enemy = new_object(
            list,
            ctx,
            enemy_template,
            ctx.players.players[0].default_team,
            0,
        )
        .unwrap();
        let collider = new_object(list, ctx, tree_template, team, 0).unwrap();
        let helper = new_object(list, ctx, tree_template, team, 0).unwrap();
        list.objects[collider].position = [100.0, 100.0, 0.0];
        list.objects[enemy].position = [103.0, 100.0, 0.0];
        list.objects[helper].position = [50.0, 100.0, 0.0];

        frame::update_objects(list, ctx).unwrap();
        assert_eq!(
            list.objects[helper].weapon_set.lock,
            WeaponLock::Temporarily
        );
        // The helper's AI took the assist order, and its weapon carries the
        // one-shot limit. The collider's own shot is harmless.
        for _ in 0..20 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(
            list.objects[helper].weapon_set.lock,
            WeaponLock::Temporarily
        );
        assert_eq!(
            list.objects[helper].weapon_set.weapons[0]
                .as_ref()
                .map(|weapon| weapon.max_shot_count),
            Some(1)
        );
    });
}

/// A W3D file of one model and its tree, named `name`: a root, then each
/// bone on it with its translation and quaternion.
fn w3d_model(model: &str, bones: &[(&str, [f32; 3], [f32; 4])]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3], q: [f32; 4]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&q));
        out
    };
    let mut pivots = vec![pivot(
        "ROOTTRANSFORM",
        u32::MAX,
        [0.0; 3],
        [0.0, 0.0, 0.0, 1.0],
    )];
    for &(n, t, q) in bones {
        pivots.push(pivot(n, 0, t, q));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

/// `Art\W3D\BARRELTANK.w3d`: two fire points on the root, so the collision
/// weapon has two barrels to rotate through.
fn barrel_art() -> RefCell<ArtLibrary> {
    let w3d = w3d_model(
        "BARRELTANK",
        &[
            ("FIREPOINT01", [10.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0]),
            ("FIREPOINT02", [20.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    );
    let art = RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\BARRELTANK.w3d")
            .then(|| w3d.clone()))
    }));
    art.borrow_mut().standard_public_bones = vec![b"FIREPOINT".to_vec()];
    art
}

#[test]
fn a_persistent_collision_weapon_rotates_its_two_barrels() {
    with_game_art(Some(barrel_art()), |list, ctx| {
        let enemy = tree_and_enemy(list, ctx, b"BarrelTank");
        let tank_template = ctx.things.find_index(b"BarrelTank").expect("a barrel tank");
        let tank = list
            .objects
            .iter()
            .position(|object| object.template == tank_template)
            .expect("the barrel tank");
        // Frame 0: barrel 0's first of two shots. The module only takes its
        // persistent weapon state on the first collision.
        frame::update_objects(list, ctx).unwrap();
        let module = list.objects[tank]
            .modules
            .iter()
            .position(|module| matches!(module.state, ModuleState::FireWeapon { .. }))
            .expect("the persistent collision weapon");
        let barrels = |list: &ObjectList| match &list.objects[tank].modules[module].state {
            ModuleState::FireWeapon {
                weapon: Some(weapon),
                ..
            } => (weapon.cur_barrel, weapon.num_shots_for_cur_barrel),
            _ => panic!("the persistent collision weapon"),
        };
        assert_eq!(barrels(list), (0, 1));
        for _ in 0..29 {
            frame::update_objects(list, ctx).unwrap();
        }
        // Frame 30: barrel 0's second shot advances to barrel 1.
        frame::update_objects(list, ctx).unwrap();
        assert_eq!(barrels(list), (1, 2));
        for _ in 0..30 {
            frame::update_objects(list, ctx).unwrap();
        }
        // Frame 60: barrel 1's first shot.
        assert_eq!(barrels(list), (1, 1));
        for _ in 0..30 {
            frame::update_objects(list, ctx).unwrap();
        }
        // Frame 90: barrel 1's second shot advances past the last barrel.
        assert_eq!(barrels(list), (2, 2));
        assert_eq!(body::health(&list.objects[enemy]), 96.0);
    });
}

#[test]
fn a_fake_building_takes_its_max_health_in_unresistable_detonated_damage() {
    with_game(|list, ctx| {
        let saboteur_template = ctx.things.find_index(b"Saboteur").expect("a saboteur");
        let building_template = ctx
            .things
            .find_index(b"FakeBuilding")
            .expect("a fake building");
        // The generic crate gate asks the module's own `isValidToExecute`
        // first: an `FS_FAKE` structure must also be an enemy, so the
        // neutral saboteur is made Player_1's enemy.
        ctx.players.players[0].set_player_relationship(1, Relationship::Enemies);
        let saboteur = new_object(list, ctx, saboteur_template, None, 0).unwrap();
        let building = new_object(
            list,
            ctx,
            building_template,
            ctx.players.players[1].default_team,
            0,
        )
        .unwrap();
        list.objects[saboteur].position = [100.0, 100.0, 0.0];
        list.objects[building].position = [103.0, 100.0, 0.0];
        let saboteur_id = list.objects[saboteur].id;

        frame::update_objects(list, ctx).unwrap();
        assert_eq!(body::health(&list.objects[building]), 0.0);
        assert!(list.objects[building].effectively_dead || list.objects[building].id == INVALID_ID);
        assert_eq!(list.objects[saboteur].id, INVALID_ID);
        assert!(list.find(saboteur_id).is_none());
    });
}
