// `FireWeaponCollide::onCollide`: what touches it is fired at with the
// module's CollideWeapon, loaded for the shot, when all the required statuses
// are present and none of the forbidden ones are. EA never writes
// `m_everFired`, so `FireOnce` never stops a later collision.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon TreeFireDealDamageWeapon
  PrimaryDamage = 5.0
  PrimaryDamageRadius = 2.0
  AttackRange = 100
  DamageType = FLAME
  DeathType = BURNED
  WeaponSpeed = 99999.0
  ClipSize = 1
  AutoReloadsClip = No
  RadiusDamageAffects = ENEMIES
End
Object BurningTree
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
    CollideWeapon = TreeFireDealDamageWeapon
    RequiredStatus = AFLAME
    FireOnce = Yes
  End
End
Object ForbiddenTree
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
    CollideWeapon = TreeFireDealDamageWeapon
    RequiredStatus = AFLAME
    ForbiddenStatus = AFLAME
    FireOnce = Yes
  End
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

/// A tree of `name` at 100,100 and `Player_1`'s enemy at 103,100, their
/// radius-5 spheres overlapping by 7.
fn tree_and_enemy(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    aflame: bool,
) -> usize {
    let tree_template = ctx.things.find_index(name).expect("a tree template");
    let enemy_template = ctx.things.find_index(b"TreeEnemy").expect("the enemy");
    let enemy_team = ctx.players.players[1].default_team;
    // The enemy first: the dirty list is a stack, so the tree's cells are
    // updated before the enemy looks in them. An immobile tree never scans.
    let enemy = new_object(list, ctx, enemy_template, enemy_team, 0).unwrap();
    let tree = new_object(list, ctx, tree_template, None, 0).unwrap();
    list.objects[tree].position = [100.0, 100.0, 0.0];
    list.objects[enemy].position = [103.0, 100.0, 0.0];
    if aflame {
        list.objects[tree].status |= status_bit("AFLAME");
    }
    enemy
}

#[test]
fn a_burning_tree_deals_five_damage_every_frame_despite_fire_once() {
    with_game(|list, ctx| {
        let enemy = tree_and_enemy(list, ctx, b"BurningTree", true);
        for expected in [95.0, 90.0, 85.0] {
            frame::update_objects(list, ctx).unwrap();
            assert_eq!(body::health(&list.objects[enemy]), expected);
        }
    });
}

#[test]
fn a_tree_without_its_required_status_does_not_fire() {
    with_game(|list, ctx| {
        let enemy = tree_and_enemy(list, ctx, b"BurningTree", false);
        for _ in 0..3 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(body::health(&list.objects[enemy]), 100.0);
    });
}

#[test]
fn a_forbidden_status_stops_the_tree_firing() {
    with_game(|list, ctx| {
        let enemy = tree_and_enemy(list, ctx, b"ForbiddenTree", true);
        for _ in 0..3 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(body::health(&list.objects[enemy]), 100.0);
    });
}

#[test]
// `SabotageFakeBuildingCrateCollide::executeCrateBehavior`: the fake
// structure takes its own maximum health in unresistable, detonated damage
// from the saboteur.
fn a_saboteur_destroys_the_fake_building_it_touches() {
    with_game(|list, ctx| {
        let saboteur_template = ctx.things.find_index(b"Saboteur").expect("a saboteur");
        let building_template = ctx
            .things
            .find_index(b"FakeBuilding")
            .expect("a fake building");
        let building_team = ctx.players.players[1].default_team;
        // The generic crate gate asks the module's own `isValidToExecute`
        // first: an `FS_FAKE` structure must also be an enemy, so the
        // neutral saboteur is made Player_1's enemy.
        ctx.players.players[0].set_player_relationship(1, Relationship::Enemies);
        let saboteur = new_object(list, ctx, saboteur_template, None, 0).unwrap();
        let building = new_object(list, ctx, building_template, building_team, 0).unwrap();
        list.objects[saboteur].position = [100.0, 100.0, 0.0];
        list.objects[building].position = [103.0, 100.0, 0.0];
        frame::update_objects(list, ctx).unwrap();
        assert!(list.objects[building].effectively_dead);
        assert_eq!(body::health(&list.objects[building]), 0.0);
    });
}
