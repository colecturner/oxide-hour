//! Attacking a bridge object: `TerrainLogic::getBridgeAttackPoints`, the
//! range and goal-range checks that use it, a turret's aim and a shot
//! (`Weapon::isWithinAttackRange`, `Weapon::isGoalPosWithinAttackRange`,
//! `AIUpdateInterface::computeAttackPath`, `TurretAI` and
//! `WeaponTemplate::fireWeaponTemplate`, TerrainLogic.cpp/Weapon.cpp/
//! AIUpdate.cpp/TurretAI.cpp).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_core::random::Random;
use iron_dunes_data::weapon::WeaponTemplate;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::chase::is_goal_pos_within_attack_range;
use iron_dunes_logic::ai::mood::is_within_attack_range;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{get_bridge_attack_points, Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Surfaces = GROUND
End
Weapon BridgeGun
  AttackRange = 1000.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = Shell
  WeaponSpeed = 60.0
End
Weapon MinimumBridgeGun
  AttackRange = 100.0
  MinimumAttackRange = 30.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = Shell
  WeaponSpeed = 60.0
End
Weapon RangeGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100000
End
Weapon ShortRangeGun
  AttackRange = 100.0
  MinimumAttackRange = 30.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100000
End
Weapon ContactGun
  AttackRange = 10.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100000
End
Weapon PathGun
  AttackRange = 30.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100000
End
Object Shell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10.0
    InitialHealth = 10.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    FirstHeight = 20.0
    SecondHeight = 20.0
    FirstPercentIndent = 30%
    SecondPercentIndent = 60%
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object BridgeGunner
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BridgeGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object MinimumBridgeGunner
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY MinimumBridgeGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object RangeShooter
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RangeGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object ShortRangeShooter
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ShortRangeGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object ContactShooter
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ContactGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object PathShooter
  KindOf = VEHICLE ATTACK_NEEDS_LINE_OF_SIGHT
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY PathGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object BridgeTurret
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      AllowsPitch = Yes
      NaturalTurretPitch = 0
      NaturalTurretAngle = 90
      FirePitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RangeGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object BridgeTarget
  KindOf = BRIDGE STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 2.0
  GeometryMinorRadius = 2.0
  GeometryHeight = 0.0
End
Object TallTarget
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 30.0
End
Object BridgeBlocker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 50.0
  GeometryHeight = 20.0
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, own, theirs);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn weapon_key(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> NameKey {
    ctx.weapons.find(name, ctx.name_keys).expect("a weapon")
}

fn weapon<'a>(ctx: &'a NewObjectContext<'_>, key: NameKey) -> &'a WeaponTemplate {
    ctx.weapons.get(key).expect("a weapon's template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn turret(list: &ObjectList, object: usize) -> iron_dunes_logic::module::Turret {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.turrets[0].clone().expect("a turret"),
        _ => unreachable!("an AI module"),
    }
}

fn ai_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn bridge_info() -> BridgeInfo {
    BridgeInfo {
        from: [100.0, 100.0, 0.0],
        to: [300.0, 100.0, 0.0],
        bridge_width: 40.0,
        from_left: [100.0, 80.0, 0.0],
        from_right: [100.0, 120.0, 0.0],
        to_left: [300.0, 80.0, 0.0],
        to_right: [300.0, 120.0, 0.0],
    }
}

/// A bridge whose first attack point is nearer in 2D but much farther in
/// 3D than the second.
fn sloped_bridge_info() -> BridgeInfo {
    BridgeInfo {
        from: [100.0, 100.0, 1000.0],
        to: [300.0, 100.0, 0.0],
        bridge_width: 40.0,
        from_left: [100.0, 80.0, 1000.0],
        from_right: [100.0, 120.0, 1000.0],
        to_left: [300.0, 80.0, 0.0],
        to_right: [300.0, 120.0, 0.0],
    }
}

/// A bridge object for the terrain list, at the given position.
fn spawn_bridge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    pos: [f32; 3],
    info: BridgeInfo,
) -> usize {
    let object = spawn(list, ctx, b"BridgeTarget", team, pos);
    let mut bridge = Bridge::new(b"Bridge".to_vec(), info);
    bridge.object = Some(list.objects[object].id);
    list.bridges.push(bridge);
    object
}

#[test]
fn attack_points_are_inset_half_the_width() {
    let mut bridge = Bridge::new(b"Bridge".to_vec(), bridge_info());
    bridge.object = Some(7);
    assert_eq!(
        get_bridge_attack_points(&[bridge], 7, [0.0, 0.0, 0.0]),
        [[120.0, 100.0, 0.0], [280.0, 100.0, 0.0]]
    );
    // A bridge object with no matching terrain bridge is attacked at its
    // own position.
    assert_eq!(
        get_bridge_attack_points(&[], 8, [50.0, 60.0, 70.0]),
        [[50.0, 60.0, 70.0], [50.0, 60.0, 70.0]]
    );
}

#[test]
fn is_within_attack_range_uses_the_nearer_point_2d() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"RangeShooter", own, [100.0, 100.0, 0.0]);
        let bridge = spawn_bridge(list, ctx, theirs, [200.0, 150.0, 0.0], bridge_info());
        let key = weapon_key(ctx, b"RangeGun");
        let gun = weapon(ctx, key);
        assert!(
            is_within_attack_range(list, ctx, shooter, bridge, gun).unwrap(),
            "225 is inside [6.25, 9506.25]"
        );

        set_position(list, ctx, shooter, [100.0, 300.0, 0.0]).unwrap();
        assert!(
            !is_within_attack_range(list, ctx, shooter, bridge, gun).unwrap(),
            "sqrt(20^2 + 200^2) - 5 is 195.998"
        );

        let short = spawn(list, ctx, b"ShortRangeShooter", own, [100.0, 100.0, 0.0]);
        let short_key = weapon_key(ctx, b"ShortRangeGun");
        let short_gun = weapon(ctx, short_key);
        assert!(
            !is_within_attack_range(list, ctx, short, bridge, short_gun).unwrap(),
            "225 is below (30 - 2.5)^2 = 756.25"
        );
    });
}

#[test]
fn goal_range_uses_the_undersized_minimum() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"ShortRangeShooter", own, [100.0, 100.0, 0.0]);
        let bridge = spawn_bridge(list, ctx, theirs, [200.0, 150.0, 0.0], bridge_info());
        let key = weapon_key(ctx, b"ShortRangeGun");
        let gun = weapon(ctx, key);
        // Point 1 is (120, 100). From a goal at (156, 100) the source's
        // five-radius body leaves 31, inside the old minimum-plus-quarter
        // 32.5 but outside `getMinimumAttackRange` plus the goal's quarter,
        // 30. (31^2 = 961; 32.5^2 = 1056.25, 30^2 = 900.)
        assert!(
            is_goal_pos_within_attack_range(list, ctx, shooter, [156.0, 100.0, 0.0], bridge, gun)
                .unwrap(),
            "961 is above the true minimum's 900"
        );
        assert!(
            !is_goal_pos_within_attack_range(list, ctx, shooter, [154.0, 100.0, 0.0], bridge, gun)
                .unwrap(),
            "29^2 = 841 is below the true minimum's 900"
        );
    });
}

#[test]
fn contact_weapon_against_a_bridge_requires_a_collision() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"ContactShooter", own, [128.0, 100.0, 0.0]);
        // Point 1 is (120, 100) and the bridge object is there too.
        let bridge = spawn_bridge(list, ctx, theirs, [120.0, 100.0, 0.0], bridge_info());
        // The collision is looked up in the partition.
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        let key = weapon_key(ctx, b"ContactGun");
        let gun = weapon(ctx, key).clone();
        // 3 inside the bridge's bounds is in range (the range is 7.5), but
        // the five-radius body's edge is at x = 123 and the box's at 122.
        assert!(
            !is_within_attack_range(list, ctx, shooter, bridge, &gun).unwrap(),
            "in range but not touching"
        );
        set_position(list, ctx, shooter, [125.0, 100.0, 0.0]).unwrap();
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        assert!(
            is_within_attack_range(list, ctx, shooter, bridge, &gun).unwrap(),
            "the five-radius body overlaps the two-radius box"
        );
    });
}

#[test]
fn contact_weapon_collision_is_found_within_the_bounding_sphere_in_3d() {
    with_game(|list, ctx, own, theirs| {
        // The target stands 5 above the shooter. Its cylinder overlaps the
        // shooter's in 2D (14 < 5 + 10) and in height, so the range check
        // passes, but `iteratePotentialCollisions` (use2D = false) measures
        // from the shooter's bare position to the target's sphere centre at
        // z = 20: sqrt(14^2 + 20^2) - 15 = 9.41 is beyond 5 * 1.1.
        let shooter = spawn(list, ctx, b"ContactShooter", own, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"TallTarget", theirs, [114.0, 100.0, 5.0]);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[target].position, [114.0, 100.0, 5.0]);
        assert_eq!(list.objects[shooter].position, [100.0, 100.0, 0.0]);
        let key = weapon_key(ctx, b"ContactGun");
        let gun = weapon(ctx, key).clone();
        assert!(
            !is_within_attack_range(list, ctx, shooter, target, &gun).unwrap(),
            "overlapping, but outside the 3D search sphere"
        );
        // Right below its centre, sqrt(0 + 20^2) - 15 = 5 is within 5.5.
        set_position(list, ctx, shooter, [114.0, 100.0, 0.0]).unwrap();
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        assert!(
            is_within_attack_range(list, ctx, shooter, target, &gun).unwrap(),
            "within the 3D search sphere and colliding"
        );
    });
}

#[test]
fn goal_position_uses_the_nearer_point_2d() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"RangeShooter", own, [100.0, 100.0, 0.0]);
        let bridge = spawn_bridge(list, ctx, theirs, [200.0, 150.0, 0.0], bridge_info());
        let key = weapon_key(ctx, b"RangeGun");
        let gun = weapon(ctx, key);
        assert!(
            is_goal_pos_within_attack_range(list, ctx, shooter, [100.0, 100.0, 0.0], bridge, gun)
                .unwrap(),
            "225 is between 6.25 and 9506.25"
        );
        assert!(
            !is_goal_pos_within_attack_range(list, ctx, shooter, [100.0, 300.0, 0.0], bridge, gun)
                .unwrap(),
            "sqrt(20^2 + 200^2) - 5 is 195.998"
        );
    });
}

#[test]
fn turret_aims_at_the_nearer_point_3d() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"BridgeTurret", own, [100.0, 100.0, 0.0]);
        // The object's centre is not the aim point: the nearer attack point
        // is (120, 100, 0), 20 from the turret.
        let bridge = spawn_bridge(list, ctx, theirs, [200.0, 150.0, 0.0], bridge_info());
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            bridge,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if turret(list, shooter).angle.abs() < 1e-3 {
                break;
            }
        }
        let turret = turret(list, shooter);
        assert!(turret.has_target);
        assert_eq!(turret.target, list.objects[bridge].id);
        assert!(
            turret.angle.abs() < 1e-3,
            "the turret aims from (100, 100) at (120, 100), not the object at (200, 150): {}",
            turret.angle
        );
    });
}

#[test]
fn turret_aim_picks_the_3d_nearer_point() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"BridgeTurret", own, [100.0, 100.0, 0.0]);
        // In 2D the first point is nearer (3.9 against 196.1), but in 3D
        // the second is (197.0 against 980.4): the original's
        // FROM_BOUNDINGSPHERE_3D check must take the second.
        let bridge = spawn_bridge(list, ctx, theirs, [200.0, 150.0, 0.0], sloped_bridge_info());
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            bridge,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        let turret = turret(list, shooter);
        assert!(
            turret.angle.abs() < 1e-3,
            "the second point is on the x axis: {}",
            turret.angle
        );
        assert!(
            turret.pitch.abs() < 0.2,
            "the second point's pitch is 0.079, the first's about 1.49: {}",
            turret.pitch
        );
    });
}

#[test]
fn attack_path_heads_for_the_nearer_point_3d() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"PathShooter", own, [100.0, 400.0, 0.0]);
        let bridge = spawn_bridge(list, ctx, theirs, [200.0, 150.0, 0.0], sloped_bridge_info());
        let points = get_bridge_attack_points(
            &list.bridges,
            list.objects[bridge].id,
            list.objects[bridge].position,
        );
        let at = list.objects[shooter].position;
        let ground = |point: [f32; 3]| [point[0], point[1], 0.0];
        assert!(
            distance(ground(at), ground(points[0])) < distance(ground(at), ground(points[1])),
            "2D"
        );
        assert!(distance(at, points[1]) < distance(at, points[0]), "3D");
        // A wall between the two points blocks every sight line from point
        // 2's side to point 1, so the search can only accept point 2's side
        // when the 3D-nearer point 2 is the one it was sent at. The bridge
        // object itself, the search's goal cell, stays clear of the wall.
        // (`findAttackPath` checks line of sight against the chosen point,
        // `reference/ea-AIPathfind.cpp:10700`.)
        let blocker = spawn(list, ctx, b"BridgeBlocker", theirs, [180.0, 90.0, 0.0]);
        iron_dunes_logic::pathfind::add_object_to_pathfind_map(list, ctx, blocker);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            bridge,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        let mut goal = None;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if let Some(path) = &ai_state(list, shooter).path {
                goal = path.last().map(|last| path.nodes[last].position);
                if goal.is_some() {
                    break;
                }
            }
        }
        let goal = goal.expect("the attack path was found");
        assert!(
            distance(ground(goal), ground(points[1])) < distance(ground(goal), ground(points[0])),
            "the path ends near the 3D nearer point's ground position: {goal:?} to {:?} against {:?}",
            points[1],
            points[0]
        );
    });
}

#[test]
fn firing_targets_the_nearer_point_but_damages_the_bridge() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"BridgeGunner", own, [100.0, 100.0, 0.0]);
        // The bridge object sits at its first attack point, so the
        // projectile's object-centred flight end is that point.
        let bridge = spawn_bridge(list, ctx, theirs, [120.0, 100.0, 0.0], bridge_info());
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            bridge,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        let shell = template(ctx, b"Shell");
        let mut projectile = None;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            projectile = list
                .objects
                .iter()
                .position(|object| object.template == shell);
            if projectile.is_some() {
                break;
            }
        }
        let projectile = projectile.expect("the projectile was fired");
        let module = list.objects[projectile]
            .modules
            .iter()
            .position(|module| matches!(module.state, ModuleState::DumbProjectile(_)))
            .expect("a dumb projectile");
        let ModuleState::DumbProjectile(state) = &list.objects[projectile].modules[module].state
        else {
            unreachable!("a dumb projectile");
        };
        assert_eq!(state.victim, list.objects[bridge].id);
        assert_eq!(state.flight_path_end, [120.0, 100.0, 0.0]);
    });
}

#[test]
fn a_shot_at_a_bridge_uses_the_undersized_minimum() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"MinimumBridgeGunner", own, [100.0, 100.0, 0.0]);
        let mut info = bridge_info();
        info.from = [114.0, 100.0, 0.0];
        info.from_left = [114.0, 80.0, 0.0];
        info.from_right = [114.0, 120.0, 0.0];
        info.to = [300.0, 100.0, 0.0];
        info.to_left = [300.0, 80.0, 0.0];
        info.to_right = [300.0, 120.0, 0.0];
        // Point 1 is (134, 100): 29 from the source's bounds. The raw
        // minimum, 30, would reject the shot; `getMinimumAttackRange` is
        // 27.5.
        let bridge = spawn_bridge(list, ctx, theirs, [134.0, 100.0, 0.0], info);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            bridge,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        let shell = template(ctx, b"Shell");
        let mut projectile = None;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            projectile = list
                .objects
                .iter()
                .position(|object| object.template == shell);
            if projectile.is_some() {
                break;
            }
        }
        let projectile = projectile.expect("the projectile was fired");
        let module = list.objects[projectile]
            .modules
            .iter()
            .position(|module| matches!(module.state, ModuleState::DumbProjectile(_)))
            .expect("a dumb projectile");
        let ModuleState::DumbProjectile(state) = &list.objects[projectile].modules[module].state
        else {
            unreachable!("a dumb projectile");
        };
        assert_eq!(state.victim, list.objects[bridge].id);
    });
}
