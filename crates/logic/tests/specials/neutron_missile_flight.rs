// `NeutronMissileUpdate`: its launch, straight run, turn toward the point
// `TargetFromDirectlyAbove` above the target, special-speed height and
// jitter, straight-down slow factor and collisions. The stock `NeutronMissile`
// values come from target/ini_dump/Data_INI_Object_weaponobjects.ini:1843-1865
// and its geometry from :1962-1965; the module data parser is
// `crates/game-data/src/module/superweapon.rs`.
//
// Most tests drive the ported launch/update/collision entry points directly;
// the last two use a real weapon, the constructed `ModuleState`, and
// `GameLogic`'s frame loop, so `weapon.rs` launch, `frame.rs` update and
// `projectile.rs` collision dispatch are exercised too.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::{ModuleData, NeutronMissileUpdateModuleData};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::missile::{
    launch_neutron_missile, neutron_missile_collision, update_neutron_missile, NeutronMissile,
    NeutronMissileState,
};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button_at_object;
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::frame;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_logic::update::UPDATE_SLEEP_NONE;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

// The stock `NeutronMissile` block. Its `HeightDieUpdate`, completion and
// slow-death modules are not part of this task.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponNeutronMissile
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon NeutronLauncher
  AttackRange = 1000.0
  PrimaryDamage = 100.0
  DelayBetweenShots = 1
  ClipSize = 0
  AutoReloadsClip = No
  ProjectileObject = NeutronMissile
  WeaponSpeed = 100.0
End
Weapon NeutronPhysicsLauncher
  AttackRange = 1000.0
  PrimaryDamage = 100.0
  DelayBetweenShots = 1
  ClipSize = 0
  AutoReloadsClip = No
  ProjectileObject = NeutronMissilePhysics
  WeaponSpeed = 100.0
End
CommandButton Command_FireNeutronAtObject
  Command = FIRE_WEAPON
  Options = NEED_TARGET_NEUTRAL_OBJECT
  WeaponSlot = PRIMARY
  MaxShotsToFire = 1
End
Object NeutronShooter
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY NeutronLauncher
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 8
End
Object NeutronShooterPhysics
  KindOf = VEHICLE
  VisionRange = 2000
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY NeutronPhysicsLauncher
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 8
End
Object TestLauncher
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 8
End
Object TestTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 8
End
Object NeutronMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = NeutronMissileUpdate ModuleTag_Neutron
    DistanceToTravelBeforeTurning = 300
    MaxTurnRate = 7200
    ForwardDamping = 0.1
    RelativeSpeed = 2.0
    TargetFromDirectlyAbove = 500
    SpecialAccelFactor = 1
    SpecialSpeedTime = 1500
    SpecialSpeedHeight = 160
    SpecialJitterDistance = 0.4
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Completion
    SpecialPowerTemplate = SuperweaponNeutronMissile
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 7
  GeometryHeight = 60
End
Object NeutronMissileNoJitter
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = NeutronMissileUpdate ModuleTag_Neutron
    DistanceToTravelBeforeTurning = 300
    MaxTurnRate = 7200
    ForwardDamping = 0.1
    RelativeSpeed = 2.0
    TargetFromDirectlyAbove = 500
    SpecialAccelFactor = 1
    SpecialSpeedTime = 1500
    SpecialSpeedHeight = 160
    SpecialJitterDistance = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 7
  GeometryHeight = 60
End
Object NeutronMissilePhysics
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = NeutronMissileUpdate ModuleTag_Neutron
    DistanceToTravelBeforeTurning = 300
    MaxTurnRate = 7200
    ForwardDamping = 0.1
    RelativeSpeed = 2.0
    TargetFromDirectlyAbove = 500
    SpecialAccelFactor = 1
    SpecialSpeedTime = 1500
    SpecialSpeedHeight = 160
    SpecialJitterDistance = 0.4
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 7
  GeometryHeight = 60
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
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

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    spawn_on(list, ctx, name, None, pos)
}

fn spawn_on(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

fn neutron_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> (usize, NeutronMissileUpdateModuleData) {
    let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
    for (index, nugget) in nuggets.iter().enumerate() {
        if nugget.name != b"NeutronMissileUpdate" {
            continue;
        }
        let module = list.objects[object]
            .modules
            .iter()
            .position(|m| matches!(m.kind, ModuleKind::Behavior(i) if i == index))
            .expect("a neutron missile update module");
        let ModuleData::NeutronMissileUpdate(data) = &ctx.things.module_data[nugget.data].data
        else {
            panic!("NeutronMissileUpdateModuleData");
        };
        return (module, data.clone());
    }
    panic!("a NeutronMissileUpdate");
}

fn x_axis(list: &ObjectList, object: usize) -> [f32; 3] {
    let r = list.objects[object].rotation.expect("a missile transform");
    [r[0][0], r[1][0], r[2][0]]
}

fn close(a: f32, b: f32, epsilon: f32) -> bool {
    (a - b).abs() <= epsilon
}

fn assert_axis(axis: [f32; 3], expected: [f32; 3], what: &str) {
    for (value, expected) in axis.iter().zip(expected) {
        assert!(
            close(*value, expected, 1e-5),
            "{what}: axis {axis:?} is not {expected:?}"
        );
    }
}

fn launch(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    missile: usize,
    launcher: usize,
    victim_pos: [f32; 3],
) -> (usize, NeutronMissileUpdateModuleData, NeutronMissile) {
    let (module, data) = neutron_module(list, ctx, missile);
    let mut state = NeutronMissile::new(&data, ctx.frame);
    launch_neutron_missile(
        list,
        ctx,
        missile,
        module,
        &data,
        Some(launcher),
        victim_pos,
        None,
        &mut state,
    )
    .unwrap();
    (module, data, state)
}

#[test]
fn a_neutron_missile_flies_straight_then_turns_to_its_intermediate_point_and_dives_at_half_speed() {
    with_game(|list, ctx| {
        let launcher = spawn(list, ctx, b"TestLauncher", [0.0, 0.0, 0.0]);
        let missile = spawn(list, ctx, b"NeutronMissile", [0.0, 0.0, 0.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);

        assert_eq!(data.initial_dist, 300.0);
        assert_eq!(data.relative_speed, 2.0);
        assert_eq!(data.target_from_directly_above, 500.0);
        assert_eq!(data.special_speed_time, 45);
        assert_eq!(state.no_turn_dist_left, 300.0);
        assert_eq!(state.state, NeutronMissileState::Launch);

        // The launch update falls by the launcher's velocity and arms it.
        assert_eq!(
            update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap(),
            UPDATE_SLEEP_NONE
        );
        assert_eq!(state.state, NeutronMissileState::Attack);
        assert!(state.is_armed);
        assert!(!state.reached_intermediate_pos);
        assert_eq!(list.objects[missile].position, [0.0, 0.0, 0.0]);

        let mut turned = false;
        let mut snapped = false;
        for frame in 1..=2000 {
            ctx.frame = frame;
            let before_pos = list.objects[missile].position;
            let before_turn = state.no_turn_dist_left;
            let already_snapped = state.reached_intermediate_pos;
            update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();

            if !already_snapped && !state.reached_intermediate_pos {
                if before_turn > 0.0 {
                    // The launch axis is +X; the special-speed movement is
                    // vertical, but the transform has not turned.
                    assert_axis(x_axis(list, missile), [1.0, 0.0, 0.0], "before turning");
                } else {
                    let to_intermed = [
                        state.intermed_pos[0] - before_pos[0],
                        state.intermed_pos[1] - before_pos[1],
                        state.intermed_pos[2] - before_pos[2],
                    ];
                    let len = (to_intermed[0] * to_intermed[0]
                        + to_intermed[1] * to_intermed[1]
                        + to_intermed[2] * to_intermed[2])
                        .sqrt();
                    let expected = to_intermed.map(|c| c / len);
                    assert_axis(x_axis(list, missile), expected, "turning");
                    turned = true;
                }
            }
            if state.reached_intermediate_pos && !already_snapped {
                snapped = true;
                break;
            }
        }

        assert!(turned, "the missile turned once its 300 units were flown");
        assert!(snapped, "the missile reached its intermediate point");
        // The snap puts it exactly at target + 500 and the next attack
        // frame points straight down with no sideways velocity.
        let position = list.objects[missile].position;
        assert!(close(position[0], 600.0, 1e-4), "snapped x: {position:?}");
        assert!(close(position[1], 0.0, 1e-4), "snapped y: {position:?}");
        assert!(position[2] < 500.0, "it moved down after the snap");
        assert_axis(x_axis(list, missile), [0.0, 0.0, -1.0], "straight down");

        // With targetFromDirectlyAbove and the intermediate point reached,
        // RelativeSpeed 2 is halved to 1, and with damping 0.1 the terminal
        // speed is 10 per frame rather than 20.
        for _ in 0..40 {
            ctx.frame += 1;
            update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        }
        assert!(close(state.vel[0], 0.0, 1e-5), "no sideways velocity");
        assert!(close(state.vel[1], 0.0, 1e-5), "no sideways velocity");
        assert!(
            close(state.vel[2], -10.0, 0.5),
            "the straight-down slow factor halves the terminal speed: {}",
            state.vel[2]
        );
    });
}

#[test]
fn the_first_update_uses_the_launchers_nonzero_transform() {
    with_game(|list, ctx| {
        let launcher = spawn(list, ctx, b"TestLauncher", [123.0, 45.0, 10.0]);
        let missile = spawn(list, ctx, b"NeutronMissile", [0.0, 0.0, 0.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);
        ctx.frame = 0;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        assert_eq!(
            list.objects[missile].position,
            [123.0, 45.0, 10.0],
            "doLaunch puts the missile at the launcher's current transform"
        );
        assert_eq!(state.height_at_launch, 10.0);
    });
}

#[test]
fn the_special_speed_height_follows_the_elapsed_curve() {
    with_game(|list, ctx| {
        let launcher = spawn(list, ctx, b"TestLauncher", [0.0, 0.0, 0.0]);
        let missile = spawn(list, ctx, b"NeutronMissile", [0.0, 0.0, 0.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);
        ctx.frame = 0;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();

        let height = |elapsed: u32| (elapsed as f32 / 45.0).powi(2) * 160.0;
        let mut z43 = 0.0;
        let mut z44 = 0.0;
        for frame in 1..=44 {
            ctx.frame = frame;
            update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
            let z = list.objects[missile].position[2];
            if frame == 15 {
                assert!(close(z, height(15), 1e-4), "frame 15 z {z}");
            }
            if frame == 30 {
                assert!(close(z, height(30), 1e-4), "frame 30 z {z}");
            }
            if frame == 43 {
                z43 = z;
            }
            if frame == 44 {
                z44 = z;
                assert!(close(z, height(44), 1e-4), "frame 44 z {z}");
            }
        }
        assert!(close(z43, height(43), 1e-4));
        assert!(close(z44, height(44), 1e-4));

        // `elapsed < SpecialSpeedTime`: at elapsed 45 the original clears
        // the drawable instance matrix but does not put the position on the
        // curve again. The previous frame's velocity is only damped, so the
        // retail height is below the curve's 160 at this frame.
        ctx.frame = 45;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        let z45 = list.objects[missile].position[2];
        let expected_z45 = z44 + (z44 - z43) * (1.0 - data.forward_damping);
        assert!(
            close(z45, expected_z45, 1e-4),
            "frame 45 z {z45}, expected {expected_z45}"
        );
        assert!(
            z45 < height(45),
            "the reference does not apply the curve at elapsed == time"
        );
    });
}

#[test]
fn the_jitter_consumes_two_ordered_logic_random_draws_per_special_speed_frame() {
    with_game(|list, ctx| {
        let launcher = spawn(list, ctx, b"TestLauncher", [0.0, 0.0, 0.0]);
        let missile = spawn(list, ctx, b"NeutronMissile", [0.0, 0.0, 0.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);
        ctx.frame = 0;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();

        for frame in 1..=15 {
            ctx.frame = frame;
            if frame == 15 {
                let mut expected = ctx.random.clone();
                let _y = expected.real_f32(-1.0, 1.0);
                let _z = expected.real_f32(-1.0, 1.0);
                update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
                assert_eq!(
                    ctx.random.state(),
                    expected.state(),
                    "Y then Z GameLogicRandomValueReal draws"
                );
            } else {
                update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
            }
        }

        // At elapsed 45 the block still runs but `elapsed < time` is false,
        // so there are no jitter draws; nor are there any after it.
        for frame in 16..=45 {
            ctx.frame = frame;
            if frame == 45 {
                let expected = ctx.random.state();
                update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
                assert_eq!(ctx.random.state(), expected);
            } else {
                update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
            }
        }
    });
}

#[test]
fn without_jitter_distance_the_special_speed_makes_no_random_draws() {
    with_game(|list, ctx| {
        let launcher = spawn(list, ctx, b"TestLauncher", [0.0, 0.0, 0.0]);
        let missile = spawn(list, ctx, b"NeutronMissileNoJitter", [0.0, 0.0, 0.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);
        ctx.frame = 0;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        let expected = ctx.random.state();
        for frame in 1..=20 {
            ctx.frame = frame;
            update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        }
        assert_eq!(ctx.random.state(), expected);
    });
}

#[test]
fn collision_ignores_the_launcher_and_detonates_on_another_object() {
    with_game(|list, ctx| {
        let launcher = spawn(list, ctx, b"TestLauncher", [0.0, 0.0, 0.0]);
        let missile = spawn(list, ctx, b"NeutronMissile", [0.0, 0.0, 0.0]);
        let other = spawn(list, ctx, b"TestTarget", [100.0, 0.0, 0.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);
        ctx.frame = 0;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        assert!(state.is_armed);

        assert!(
            neutron_missile_collision(list, ctx, missile, module, &mut state, Some(launcher))
                .unwrap()
        );
        assert_eq!(state.state, NeutronMissileState::Attack);
        assert!(!list.objects[missile].effectively_dead);

        assert!(
            neutron_missile_collision(list, ctx, missile, module, &mut state, Some(other)).unwrap()
        );
        assert_eq!(state.state, NeutronMissileState::Dead);
        assert!(list.objects[missile].effectively_dead);
        assert_ne!(
            list.objects[missile].status & (1 << 5),
            0,
            "OBJECT_STATUS_NO_COLLISIONS"
        );
    });
}

#[test]
fn a_missing_launcher_destroys_the_missile_before_launch() {
    with_game(|list, ctx| {
        let launcher = spawn(list, ctx, b"TestLauncher", [0.0, 0.0, 0.0]);
        let missile = spawn(list, ctx, b"NeutronMissile", [0.0, 0.0, 0.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);
        destroy_object(list, ctx, launcher).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(list.objects[launcher].id).is_none());

        ctx.frame = 0;
        assert_eq!(
            update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap(),
            UPDATE_SLEEP_NONE
        );
        assert_ne!(
            list.objects[missile].status & OBJECT_STATUS_DESTROYED,
            0,
            "the missile is destroyed"
        );
        assert!(!state.is_armed);
        assert_eq!(state.launcher, oxide_hour_logic::object::INVALID_ID);
    });
}

/// The missile the weapon made, in creation order.
fn fired_missile(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<usize> {
    let wanted = ctx.things.find_index(name)?;
    list.objects
        .iter()
        .position(|object| object.template == wanted)
}

fn completion_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            list.objects[object].modules[module].kind,
            ModuleKind::Behavior(i) if nuggets[i].name == b"SpecialPowerCompletionDie"
        )
    })
}

#[test]
fn a_stock_neutron_weapon_launch_fills_the_module_and_the_frame_loop_flies_it() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1]
            .default_team
            .expect("the human player's team");
        let shooter = spawn_on(list, ctx, b"NeutronShooter", Some(own), [0.0, 0.0, 0.0]);
        let target = spawn(list, ctx, b"TestTarget", [400.0, 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_command_button_at_object(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireNeutronAtObject"),
            target,
            oxide_hour_logic::module::CommandSource::Script,
        )
        .unwrap();

        let mut missile = None;
        for _ in 0..120 {
            frame::update_objects(list, ctx).unwrap();
            missile = fired_missile(list, ctx, b"NeutronMissile");
            if missile.is_some() {
                break;
            }
        }
        let missile = missile.expect("the weapon launches a neutron missile");
        let (module, _) = neutron_module(list, ctx, missile);
        let state = match &list.objects[missile].modules[module].state {
            ModuleState::NeutronMissile(state) => state.as_ref(),
            other => panic!("not a neutron missile: {other:?}"),
        };
        assert_eq!(state.launcher, list.objects[shooter].id);
        assert_eq!(
            state.target_pos, list.objects[target].position,
            "an object target is aimed at its bottom-center position"
        );
        assert_eq!(
            state.intermed_pos,
            [
                list.objects[target].position[0],
                list.objects[target].position[1],
                list.objects[target].position[2] + 500.0
            ]
        );
        assert!(
            state.is_armed && state.state == NeutronMissileState::Attack,
            "the constructed module updates on its creation frame"
        );
        assert!(
            state.launch_transform.is_none() && state.launch_attach.is_some(),
            "the launch offset is resolved at the first update, with its slot and barrel"
        );
        let completion = completion_module(list, ctx, missile)
            .expect("the stock projectile's SpecialPowerCompletionDie");
        assert!(
            matches!(
                list.objects[missile].modules[completion].state,
                ModuleState::StructureCollapse(_)
            ),
            "the projectile die's creator was set to the firing object"
        );

        let before = list.objects[missile].position;
        for _ in 0..10 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_ne!(
            list.objects[missile].position, before,
            "the frame loop keeps flying the weapon's projectile"
        );
    });
}

#[test]
fn the_terrain_check_uses_the_missiles_own_bridge_layer_height() {
    with_game(|list, ctx| {
        // A flat deck at z = 50 over the whole test area.
        let info = BridgeInfo {
            from: [0.0, 0.0, 50.0],
            to: [200.0, 200.0, 50.0],
            bridge_width: 40.0,
            from_left: [0.0, 0.0, 50.0],
            from_right: [0.0, 200.0, 50.0],
            to_left: [200.0, 0.0, 50.0],
            to_right: [200.0, 200.0, 50.0],
        };
        let mut bridge = Bridge::new(b"TestBridge".to_vec(), info);
        bridge.layer = 2;
        list.bridges.push(bridge);

        let launcher = spawn(list, ctx, b"TestLauncher", [0.0, 0.0, 10.0]);
        let missile = spawn(list, ctx, b"NeutronMissilePhysics", [0.0, 0.0, 10.0]);
        let (module, data, mut state) = launch(list, ctx, missile, launcher, [600.0, 0.0, 0.0]);
        ctx.frame = 0;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        assert!(state.is_armed && state.state == NeutronMissileState::Attack);

        // Between the deck at 50 and the ground at 0: above the bare
        // ground, below the layer the missile is on.
        ctx.frame = 60;
        set_position(list, ctx, missile, [100.0, 100.0, 40.0]).unwrap();
        list.objects[missile].layer = 2;
        update_neutron_missile(list, ctx, missile, module, &data, &mut state).unwrap();
        assert_eq!(
            state.state,
            NeutronMissileState::Dead,
            "isAboveTerrain measures against the bridge layer, not the ground"
        );
        assert!(list.objects[missile].effectively_dead);
    });
}

#[test]
fn a_physics_neutron_missile_detonates_on_the_ground_through_the_projectile_dispatch() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1]
            .default_team
            .expect("the human player's team");
        let shooter = spawn_on(
            list,
            ctx,
            b"NeutronShooterPhysics",
            Some(own),
            [0.0, 0.0, 0.0],
        );
        let target = spawn(list, ctx, b"TestTarget", [400.0, 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_command_button_at_object(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireNeutronAtObject"),
            target,
            oxide_hour_logic::module::CommandSource::Script,
        )
        .unwrap();

        let mut missile = None;
        for _ in 0..120 {
            frame::update_objects(list, ctx).unwrap();
            missile = fired_missile(list, ctx, b"NeutronMissilePhysics");
            if missile.is_some() {
                break;
            }
        }
        let missile = missile.expect("the weapon launches a physics neutron missile");
        let (module, data) = neutron_module(list, ctx, missile);
        assert_eq!(data.relative_speed, 2.0);

        // Put it underground; the next frame's physics update hands the
        // ground collision to `projectileHandleCollision`.
        set_position(list, ctx, missile, [100.0, 100.0, -1.0]).unwrap();
        frame::update_objects(list, ctx).unwrap();
        let state = match &list.objects[missile].modules[module].state {
            ModuleState::NeutronMissile(state) => state.as_ref(),
            other => panic!("not a neutron missile: {other:?}"),
        };
        assert_eq!(state.state, NeutronMissileState::Dead);
        assert!(list.objects[missile].effectively_dead);
        assert_ne!(
            list.objects[missile].status & (1 << 5),
            0,
            "OBJECT_STATUS_NO_COLLISIONS"
        );
    });
}
