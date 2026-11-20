// `PhysicsBehavior`'s stunned path: a stunned object whose speed falls
// below `STUN_RELIEF_EPSILON` or which is not significantly above the
// terrain clears the flag on its next update, and a stunned object that
// bounces while upside down or off the map is killed
// (`testStunnedUnitForDestruction`). The tests set the flag through
// `PhysicsBehavior::setStunned`, and the model condition a shockwave would.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::art::condition_bit;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::physics::{self, Physics, IS_STUNNED};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Bouncer
  KindOf = VEHICLE
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
    AllowBouncing = Yes
    MinFallHeightForDamage = 10000
  End
End
ObjectCreationList OCL_Marker
  CreateObject
    ObjectNames = Marker
    Disposition = LIKE_EXISTING
  End
End
Object Dropper
  KindOf = VEHICLE
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
    AllowBouncing = Yes
    MinFallHeightForDamage = 10000
  End
  Behavior = CreateObjectDie ModuleTag_Die
    CreationList = OCL_Marker
  End
End
Object Marker
  KindOf = IMMOBILE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
";

/// An upside-down rotation: roll a half turn about x.
const UPSIDE_DOWN: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];
/// A level rotation whose z axis has exactly zero Z: `handleBounce` treats
/// "not above zero" as upside down.
const LEVEL_Z_ZERO: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    let height_map = WorldHeightMap {
        width: 20,
        height: 20,
        data: vec![16; 400],
        boundaries: vec![(19, 19)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
        frame: 1,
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, pos: [f32; 3]) -> usize {
    let template = ctx.things.find_index(b"Bouncer").expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    // `PhysicsBehavior`'s constructor wakes next frame
    // (`reference/ea-PhysicsUpdate.cpp:72,234-236`), so let the creation
    // frame pass before a test's own update integrates it.
    update_objects(list, ctx).unwrap();
    object
}

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

fn physics_state(list: &ObjectList, object: usize) -> &Physics {
    let module = physics_module(list, object);
    let ModuleState::Physics(p) = &list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p
}

fn fall(list: &mut ObjectList, object: usize, velocity_z: f32) {
    let module = physics_module(list, object);
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p.vel = [0.0, 0.0, velocity_z];
}

#[test]
fn a_stunned_object_bouncing_upside_down_is_killed() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 20.0]);
        list.objects[object].rotation = Some(UPSIDE_DOWN);
        physics::set_stunned(list, ctx, object, true);
        fall(list, object, -30.0);

        update_objects(list, ctx).unwrap();

        assert!(list.objects[object].effectively_dead);
    });
}

#[test]
fn an_upright_stunned_object_survives_the_same_bounce() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 20.0]);
        physics::set_stunned(list, ctx, object, true);
        // As a shockwave leaves it (`ea-Object.cpp:1858`).
        list.objects[object].module_conditions |= condition_bit("STUNNED_FLAILING");
        fall(list, object, -30.0);

        update_objects(list, ctx).unwrap();

        assert!(!list.objects[object].effectively_dead);
        assert!(!list.objects[object].off_map);
        // Fast and still significantly above the terrain, it stays stunned.
        assert_ne!(physics_state(list, object).flags & IS_STUNNED, 0);
        // Hitting the ground, it goes from flailing to just stunned
        // (`ea-PhysicsUpdate.cpp:789-794`).
        let conditions = list.objects[object].module_conditions;
        assert_eq!(conditions & condition_bit("STUNNED_FLAILING"), 0);
        assert_ne!(conditions & condition_bit("STUNNED"), 0);
    });
}

#[test]
fn an_upside_down_object_that_is_not_stunned_is_righted_by_the_bounce() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 20.0]);
        let yaw = 0.6_f32;
        let (c, s) = (yaw.cos(), yaw.sin());
        // Roll PI about x on top of a nonzero yaw: the z axis is straight
        // down, so `handleBounce` treats it as upside down.
        list.objects[object].rotation = Some([[c, s, 0.0], [s, -c, 0.0], [0.0, 0.0, -1.0]]);
        fall(list, object, -30.0);

        update_objects(list, ctx).unwrap();

        assert!(!list.objects[object].effectively_dead);
        assert_eq!(physics_state(list, object).flags & IS_STUNNED, 0);
        // After the bounce the object is righted at its yaw: pitch and roll
        // are zero and the yaw is kept.
        let rotation = list.objects[object].rotation.expect("a whole rotation");
        assert_eq!(
            [rotation[0][2], rotation[1][2], rotation[2][2]],
            [0.0, 0.0, 1.0]
        );
        let kept = (f64::from(rotation[1][0])).atan2(f64::from(rotation[0][0])) as f32;
        assert!((kept - yaw).abs() < 1e-5, "yaw {kept} != {yaw}");
    });
}

#[test]
fn a_stunned_bounce_after_a_righting_bounce_does_not_kill_it() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 20.0]);
        let yaw = 0.6_f32;
        let (c, s) = (yaw.cos(), yaw.sin());
        list.objects[object].rotation = Some([[c, s, 0.0], [s, -c, 0.0], [0.0, 0.0, -1.0]]);
        fall(list, object, -30.0);
        update_objects(list, ctx).unwrap();
        assert!(!list.objects[object].effectively_dead);
        assert_eq!(
            list.objects[object].rotation.expect("a whole rotation")[2][2],
            1.0
        );

        // Drop the now-righted object again and stun it before the bounce.
        // Without the post-bounce righting its z axis would still be at or
        // below zero, and `testStunnedUnitForDestruction` would kill it.
        set_position(list, ctx, object, [100.0, 100.0, 20.0]).unwrap();
        let module = physics_module(list, object);
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module")
        };
        p.vel = [0.0, 0.0, -30.0];
        p.accel = [0.0; 3];
        physics::set_stunned(list, ctx, object, true);
        update_objects(list, ctx).unwrap();

        assert!(!list.objects[object].effectively_dead);
        assert!(!list.objects[object].off_map);
        assert_eq!(
            list.objects[object].rotation.expect("a whole rotation")[2][2],
            1.0
        );
    });
}

#[test]
fn a_stunned_object_whose_z_axis_is_exactly_zero_is_killed_by_the_bounce() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 20.0]);
        list.objects[object].rotation = Some(LEVEL_Z_ZERO);
        physics::set_stunned(list, ctx, object, true);
        fall(list, object, -30.0);

        update_objects(list, ctx).unwrap();

        // The z axis of zero is not above zero, so `handleBounce` rolls it
        // upside down before `testStunnedUnitForDestruction`.
        assert!(list.objects[object].effectively_dead);
    });
}

#[test]
fn a_stunned_object_killed_by_its_bounce_dies_rolled_upside_down_where_it_was() {
    with_game(|list, ctx| {
        let template = ctx.things.find_index(b"Dropper").expect("a template");
        // Owned, so the creation list has a player's team to create on.
        let team = ctx.players.players[1].default_team;
        let object = new_object(list, ctx, template, team, 0).unwrap();
        set_position(list, ctx, object, [100.0, 100.0, 20.0]).unwrap();
        update_objects(list, ctx).unwrap();
        // Pitched up a quarter turn: the x axis points up and the z axis
        // lies flat, so `handleBounce` rolls it upside down at its yaw.
        list.objects[object].rotation = Some([[0.0, 0.0, 1.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]]);
        physics::set_stunned(list, ctx, object, true);
        fall(list, object, -30.0);

        update_objects(list, ctx).unwrap();

        assert!(list.objects[object].effectively_dead);
        // `setAngles` set the dying object's own matrix before
        // `testStunnedUnitForDestruction`, so its `CreateObjectDie`'s
        // LIKE_EXISTING object copies the upside-down matrix, at the
        // position the object had before this update moved it.
        let marker = ctx.things.find_index(b"Marker").expect("a template");
        let mut created = None;
        for _ in 0..3 {
            created = list.objects.iter().position(|o| o.template == marker);
            if created.is_some() {
                break;
            }
            update_objects(list, ctx).unwrap();
        }
        let created = &list.objects[created.expect("the die module's object")];
        let rotation = created.rotation.expect("a whole rotation");
        assert_eq!(rotation[0][0], 1.0);
        assert_eq!(rotation[2][2], -1.0);
        assert_eq!(created.position, [100.0, 100.0, 20.0]);
    });
}

#[test]
fn a_stunned_object_off_the_map_that_bounces_is_killed() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [-100.0, -100.0, 20.0]);
        assert!(list.objects[object].off_map);
        physics::set_stunned(list, ctx, object, true);
        fall(list, object, -30.0);

        update_objects(list, ctx).unwrap();

        assert!(list.objects[object].effectively_dead);
    });
}

#[test]
fn a_high_stunned_object_below_the_relief_speed_clears_the_flag() {
    with_game(|list, ctx| {
        // 10 above the ground, which is significantly above the terrain.
        let object = spawn(list, ctx, [100.0, 100.0, 20.0]);
        physics::set_stunned(list, ctx, object, true);
        // Gravity is -1: after integration the vertical speed is -0.4, below
        // `STUN_RELIEF_EPSILON`, so the velocity clause clears the flag even
        // though the object is still high above the terrain.
        let module = physics_module(list, object);
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module")
        };
        p.vel = [0.0, 0.0, 0.6];

        update_objects(list, ctx).unwrap();

        assert_eq!(physics_state(list, object).flags & IS_STUNNED, 0);
        assert!(!list.objects[object].effectively_dead);
        assert!(list.objects[object].position[2] > 10.0);
    });
}

#[test]
fn a_slow_or_grounded_stunned_object_clears_the_flag() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 10.0]);
        physics::set_stunned(list, ctx, object, true);
        list.objects[object].module_conditions |= condition_bit("STUNNED");
        assert_ne!(physics_state(list, object).flags & IS_STUNNED, 0);

        update_objects(list, ctx).unwrap();

        assert_eq!(physics_state(list, object).flags & IS_STUNNED, 0);
        // The relief clears the stunned model condition
        // (`ea-PhysicsUpdate.cpp:704-705`).
        assert_eq!(
            list.objects[object].module_conditions & condition_bit("STUNNED"),
            0
        );
        assert!(!list.objects[object].effectively_dead);
        assert_eq!(list.objects[object].position[2], 10.0);
    });
}
