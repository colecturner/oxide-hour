//! `AIAttackState`'s use of a weapon's recorded leech range: a weapon with
//! `m_leechWeaponRangeActive` set has unlimited range for the rest of its
//! attack (`outOfWeaponRangeObject` gates both its blocked-view and
//! isWithinAttackRange checks on `!hasLeechRange()`,
//! `reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIStates.cpp:1140-1150`),
//! and aborting the attack clears the flag on every weapon slot
//! (`AIAttackState::onExit` calling `Object::clearLeechRangeModeForAllWeapons`,
//! `AIStates.cpp:5714`; `WeaponSet.cpp:1125-1136`).
//!
//! Weapon values follow the stock 1.04 shape: a leech-range weapon with a
//! short attack range and a fast shot. A plain gun of the same range is the
//! contrast: it must still chase a target beyond that range.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::frame;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::{fire_current_weapon_at_position, Weapon};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionGLA
  Side = GLA
  PlayableSide = Yes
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
  ClipSize = 2
  ClipReloadTime = 0
  AutoReloadsClip = No
End
Locomotor TankTracks
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Weapon PlainGun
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
Object LeechTank
  KindOf = VEHICLE
  VisionRange = 300
  WeaponSet
    Conditions = None
    Weapon = PRIMARY LeechGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10.0
  End
  Locomotor = SET_NORMAL TankTracks
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
End
Object PlainTank
  KindOf = VEHICLE
  VisionRange = 300
  WeaponSet
    Conditions = None
    Weapon = PRIMARY PlainGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10.0
  End
  Locomotor = SET_NORMAL TankTracks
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// A leech shooter and an enemy 200 units away, well beyond the gun's 100
/// unit range, with the two players at war.
fn spawn_far_pair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    own: usize,
    shooter_name: &[u8],
) -> (usize, usize) {
    let shooter = spawn(list, ctx, shooter_name, own, [100.0, 100.0, 0.0]);
    let target = spawn(list, ctx, b"EnemyTank", 0, [300.0, 100.0, 0.0]);
    ctx.players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    partition::update(list, ctx).unwrap();
    (shooter, target)
}

#[test]
fn an_active_leech_range_weapon_attacks_a_victim_beyond_its_attack_range() {
    with_game(|list, ctx, own| {
        let (shooter, target) = spawn_far_pair(list, ctx, own, b"LeechTank");
        // A real position shot creates the weapon set and records the leech
        // mode in `privateFireWeapon`; aimed at empty ground so it hurts
        // nothing. Refill the one-round clip for the attack.
        fire_current_weapon_at_position(list, ctx, shooter, [1000.0, 1000.0, 0.0]).unwrap();
        assert!(list.objects[shooter].weapon_set.weapons[0]
            .as_ref()
            .expect("a weapon")
            .has_leech_range());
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

        for _ in 0..20 {
            frame::update_objects(list, ctx).unwrap();
        }
        // The template's own leech-range maximum-range bypass alone would not
        // be enough: without `outOfWeaponRangeObject` honouring the flag the
        // attack would have chased instead of entering FIRE_WEAPON.
        assert_eq!(body::health(&list.objects[target]), 99.0);
    });
}

#[test]
fn an_inactive_leech_template_still_chases_a_victim_beyond_its_range() {
    with_game(|list, ctx, own| {
        let (shooter, target) = spawn_far_pair(list, ctx, own, b"LeechTank");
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
        let start = list.objects[shooter].position;
        let victim = list.objects[target].position;
        let distance_to_victim = |position: [f32; 3]| {
            let (dx, dy) = (position[0] - victim[0], position[1] - victim[1]);
            (dx * dx + dy * dy).sqrt()
        };

        for _ in 0..40 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert!(!weapon(list, shooter).has_leech_range());
        // `outOfWeaponRangeObject` is true, so AIM enters CHASE_TARGET and the
        // tank closes the distance rather than aborting or shooting.
        let end = list.objects[shooter].position;
        assert!(
            end[0] > start[0] + 1.0,
            "the inactive leech weapon chased: {start:?} -> {end:?}"
        );
        assert!(distance_to_victim(end) < distance_to_victim(start));
        // No FIRE_WEAPON state was entered, so no shot was fired.
        assert_eq!(body::health(&list.objects[target]), 100.0);
    });
}

#[test]
fn ending_the_attack_clears_leech_range() {
    with_game(|list, ctx, own| {
        let (shooter, target) = spawn_far_pair(list, ctx, own, b"LeechTank");
        // A real position shot makes the weapon set and sets the leech mode;
        // refill the one-round clip for the attack.
        fire_current_weapon_at_position(list, ctx, shooter, [1000.0, 1000.0, 0.0]).unwrap();
        assert!(list.objects[shooter].weapon_set.weapons[0]
            .as_ref()
            .is_some_and(Weapon::has_leech_range));
        // Every loaded slot is in leech mode and loaded for the one shot.
        for weapon in list.objects[shooter]
            .weapon_set
            .weapons
            .iter_mut()
            .flatten()
        {
            weapon.set_leech_range_active(true);
        }
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            target,
            1,
            CommandSource::Player,
        )
        .unwrap();

        // The one-shot clip empties, `attackStep` returns FAILURE and
        // `AIAttackState::onExit` runs.
        let mut fired = false;
        for _ in 0..20 {
            frame::update_objects(list, ctx).unwrap();
            if body::health(&list.objects[target]) == 99.0 {
                fired = true;
            }
            if fired
                && list.objects[shooter].weapon_set.weapons[0]
                    .as_ref()
                    .is_some_and(|weapon| !weapon.has_leech_range())
            {
                break;
            }
        }
        assert!(fired, "the shot landed before the abort");
        assert!(list.objects[shooter]
            .weapon_set
            .weapons
            .iter()
            .flatten()
            .all(|weapon| !weapon.has_leech_range()));
    });
}
