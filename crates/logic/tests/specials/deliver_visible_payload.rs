// `DeliverPayloadAIUpdate`'s visible payloads and dive strafing: A10-shaped
// data drops `VisibleItemsDroppedPerInterval` copies of the payload template
// on each drop interval, numbered by `VisibleItemsDelivered`, and a diving
// aircraft below five units of vertical speed fires its strafing slot at the
// point behind the target the original computes.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::ocl::{DeliverPayloadData, OclNugget};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::deliver::{deliver_payload, Deliver, DeliverState, DiveState};
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::physics::Physics;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon StrafeWeapon
  AttackRange = 500.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 100000.0
  DelayBetweenShots = 10000
  ClipSize = 2
  ClipReloadTime = 10000
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 30
  Braking = 30
  TurnRate = 90
End
Weapon BombWeapon
  AttackRange = 500.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ClipSize = 0
End
Object A10Plane
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY StrafeWeapon
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object VisibleBomb
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object Victim
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object VisibleBombProjectile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    FirstHeight = 10
    SecondHeight = 10
    FirstPercentIndent = 30%
    SecondPercentIndent = 60%
    OrientToFlightPath = No
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
ObjectCreationList OCL_VisibleDeliver
  DeliverPayload
    Transport = A10Plane
    StartAtPreferredHeight = Yes
    StartAtMaxSpeed = Yes
    MaxAttempts = 1
    DeliveryDistance = 100
    DropDelay = 500
    VisibleDropBoneBaseName = DropBone
    VisibleNumBones = 6
    VisibleItemsDroppedPerInterval = 2
    VisiblePayloadTemplateName = VisibleBomb
  End
End
ObjectCreationList OCL_StrafeDeliver
  DeliverPayload
    Transport = A10Plane
    MaxAttempts = 1
    DeliveryDistance = 20
    DiveStartDistance = 500
    DiveEndDistance = 300
    StrafingWeaponSlot = PRIMARY
    VisibleNumBones = 0
  End
End
ObjectCreationList OCL_ProjectileDeliver
  DeliverPayload
    Transport = A10Plane
    MaxAttempts = 1
    DeliveryDistance = 500
    DropDelay = 0
    VisibleNumBones = 1
    VisibleItemsDroppedPerInterval = 1
    VisiblePayloadTemplateName = VisibleBombProjectile
    VisiblePayloadWeaponTemplate = BombWeapon
  End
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
    // The delivery target sits at the origin of the terrain-less world, whose
    // partition is one cell wide; make that cell cover the shot's offset.
    data.global_data.partition_cell_size = 1000.0;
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
    list.partition.init(&data.global_data, None);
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
    f(&mut list, &mut ctx);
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

fn physics_state_mut(list: &mut ObjectList, object: usize) -> &mut Physics {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|module| matches!(module.state, ModuleState::Physics(_)))
        .expect("a physics module");
    match &mut list.objects[object].modules[module].state {
        ModuleState::Physics(physics) => physics,
        _ => unreachable!("a physics module"),
    }
}

/// Set the logic physics velocity, as a delivery transport starts with
/// its locomotor's speed.
fn set_velocity(list: &mut ObjectList, object: usize, velocity: [f32; 3]) {
    let physics = physics_state_mut(list, object);
    physics.vel = velocity;
    physics.vel_mag = -1.0;
}

fn deliver_data(ctx: &mut NewObjectContext<'_>, ocl: &[u8]) -> DeliverPayloadData {
    let key = ctx.name_keys.name_to_key(ocl);
    let list = ctx.ocls.lists.get(&key).expect("an object creation list");
    list.nuggets
        .iter()
        .find_map(|nugget| match nugget {
            OclNugget::DeliverPayload(deliver) => Some(deliver.data.clone()),
            _ => None,
        })
        .expect("a delivery")
}

fn deliver_of(list: &ObjectList, object: usize) -> Option<&Deliver> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Ai(ai) => ai.deliver.as_deref(),
            _ => None,
        })
}

fn bomb_indices(list: &ObjectList, template: usize) -> Vec<usize> {
    list.objects
        .iter()
        .enumerate()
        .filter(|(_, object)| object.template == template)
        .map(|(index, _)| index)
        .collect()
}

fn step(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    frame: u32,
) -> Result<(), (u32, String)> {
    update_objects(list, ctx).map_err(|error| (frame, error.to_string()))
}

/// Put the fixture aircraft back at the origin with the given velocity, so
/// the dive arithmetic sees exactly the planned distance and planar speed.
fn place_aircraft(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    plane: usize,
    velocity_z: f32,
) {
    set_position(list, ctx, plane, [0.0, 0.0, 0.0]).unwrap();
    set_orientation(list, ctx, plane, 0.0).unwrap();
    let physics = physics_state_mut(list, plane);
    physics.vel = [100.0, 0.0, velocity_z];
    physics.vel_mag = -1.0;
    physics.accel = [0.0; 3];
    physics.prev_accel = [0.0; 3];
}

struct Strafe {
    /// The PRIMARY weapon fired this frame.
    fired: bool,
    health: f32,
    ammo: Option<i32>,
    last_fire_frame: u32,
    frame: u32,
}

/// Advance to a `DIVING` frame at exactly the end distance, then run the
/// frame whose strafe arithmetic uses the given vertical velocity.
fn run_strafe(velocity_z: f32) -> Strafe {
    let mut result = Strafe {
        fired: false,
        health: 100.0,
        ammo: None,
        last_fire_frame: 0,
        frame: 0,
    };
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plane = spawn(list, ctx, b"A10Plane", [0.0, 0.0, 0.0], team);
        let ai = pathfind::ai_module(list, plane).expect("the delivery AI");
        let data = deliver_data(ctx, b"OCL_StrafeDeliver");
        deliver_payload(
            list,
            ctx,
            plane,
            ai,
            [0.0, 0.0, 0.0],
            [300.0, 0.0, 0.0],
            &data,
        )
        .unwrap();
        let victim = spawn(list, ctx, b"Victim", [367.0, 0.0, 0.0], team);

        // The delivery module is first scheduled after the object is made,
        // so advance until the pre-dive frame has run. Put the aircraft back
        // before every frame, since moving it is not what this checks.
        place_aircraft(list, ctx, plane, velocity_z);
        let mut diving = false;
        for _ in 0..4 {
            if let Err((frame, message)) = step(list, ctx, ctx.frame) {
                panic!("frame {frame}: {message}");
            }
            diving = deliver_of(list, plane)
                .is_some_and(|deliver| deliver.dive_state == DiveState::Diving);
            if diving {
                break;
            }
            place_aircraft(list, ctx, plane, velocity_z);
        }
        assert!(diving, "the delivery never entered its dive");
        // The frame whose distance and velocity the original's strafe reads.
        place_aircraft(list, ctx, plane, velocity_z);
        let frame = ctx.frame;
        if let Err((frame, message)) = step(list, ctx, ctx.frame) {
            panic!("frame {frame}: {message}");
        }
        let weapon = list.objects[plane].weapon_set.weapons[0].as_ref();
        let fired = weapon.is_some_and(|weapon| weapon.last_fire_frame == frame);
        result = Strafe {
            fired,
            health: body::health(&list.objects[victim]),
            ammo: weapon.map(|weapon| weapon.ammo_in_clip),
            last_fire_frame: weapon.map_or(0, |weapon| weapon.last_fire_frame),
            frame,
        };
    });
    result
}

#[test]
fn visible_payloads_drop_two_at_a_time_at_the_aircraft() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plane = spawn(list, ctx, b"A10Plane", [-150.0, 0.0, 100.0], team);
        set_orientation(list, ctx, plane, 0.0).unwrap();
        let ai = pathfind::ai_module(list, plane).expect("the delivery AI");
        let data = deliver_data(ctx, b"OCL_VisibleDeliver");
        deliver_payload(
            list,
            ctx,
            plane,
            ai,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            &data,
        )
        .unwrap();
        set_velocity(list, plane, [1.0, 0.0, 0.0]);
        let bomb_template = ctx.things.find_index(b"VisibleBomb").expect("the payload");
        let mut counts = Vec::new();
        let mut saw_six = false;
        let mut saw_head_off_map = false;
        while ctx.frame < 500 {
            let before = bomb_indices(list, bomb_template);
            let plane_before = list.objects[plane].position;
            if let Err((frame, message)) = step(list, ctx, ctx.frame) {
                panic!("frame {frame}: {message}");
            }
            let after = bomb_indices(list, bomb_template);
            if after.len() != before.len() {
                assert!(after.len() > before.len(), "a payload disappeared");
                for &bomb in &after[before.len()..] {
                    // No art library: each payload falls back to the aircraft's
                    // position. Pathfinding and physics move the aircraft
                    // during the drop frame, so allow a frame's travel.
                    let at = list.objects[bomb].position;
                    let distance = ((at[0] - plane_before[0]).powi(2)
                        + (at[1] - plane_before[1]).powi(2)
                        + (at[2] - plane_before[2]).powi(2))
                    .sqrt();
                    assert!(
                        distance <= 1.5,
                        "payload at {at:?} is not at the aircraft {plane_before:?}"
                    );
                }
                counts.push(after.len());
            }
            if let Some(deliver) = deliver_of(list, plane) {
                saw_six |= deliver.visible_items_delivered == 6;
                saw_head_off_map |= deliver.state == DeliverState::HeadOffMap;
            }
            if saw_six && saw_head_off_map {
                break;
            }
        }
        assert_eq!(counts, [2, 4, 6], "two payloads per drop interval");
        let deliver = deliver_of(list, plane).expect("the delivery");
        assert_eq!(deliver.visible_items_delivered, 6);
        assert!(
            saw_head_off_map,
            "the delivery did not finish its drops successfully"
        );
    });
}

#[test]
fn a_dive_below_five_vertical_speed_strafes_at_the_computed_point() {
    let slow = run_strafe(4.9);
    assert!(slow.fired, "4.9 units/frame did not strafe");
    // target 300 - 0.33 * (100 * 1.0) + (100 * 1.0) = 367.
    assert_eq!(slow.health, 90.0, "the strafe was not aimed at [367, 0]");
    assert_eq!(slow.last_fire_frame, slow.frame);

    let fast = run_strafe(5.0);
    assert!(!fast.fired, "5.0 units/frame strafed");
    assert_eq!(fast.health, 100.0, "the victim was hit at 5.0");
}

#[test]
fn one_strafe_frame_fires_the_primary_slot_once() {
    let strafe = run_strafe(4.9);
    assert!(strafe.fired);
    assert_eq!(strafe.last_fire_frame, strafe.frame);
    // One round out of a two-round clip; no second shot on the frame.
    assert_eq!(strafe.ammo, Some(1));
    assert_eq!(strafe.health, 90.0);
}

#[test]
fn a_visible_projectile_payload_fires_at_the_target() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plane = spawn(list, ctx, b"A10Plane", [0.0, 0.0, 0.0], team);
        set_orientation(list, ctx, plane, 0.0).unwrap();
        let ai = pathfind::ai_module(list, plane).expect("the delivery AI");
        let data = deliver_data(ctx, b"OCL_ProjectileDeliver");
        deliver_payload(
            list,
            ctx,
            plane,
            ai,
            [0.0, 0.0, 0.0],
            [300.0, 0.0, 0.0],
            &data,
        )
        .unwrap();
        let projectile_template = ctx
            .things
            .find_index(b"VisibleBombProjectile")
            .expect("the visible projectile");
        let mut projectile = None;
        for _ in 0..10 {
            if let Err((frame, message)) = step(list, ctx, ctx.frame) {
                panic!("frame {frame}: {message}");
            }
            projectile = list
                .objects
                .iter()
                .position(|object| object.template == projectile_template);
            if projectile.is_some() {
                break;
            }
        }
        let projectile = projectile.expect("the visible projectile was made");
        let module = list.objects[projectile]
            .modules
            .iter()
            .position(|module| matches!(module.state, ModuleState::DumbProjectile(_)))
            .expect("a dumb projectile");
        let ModuleState::DumbProjectile(state) = &list.objects[projectile].modules[module].state
        else {
            unreachable!("a dumb projectile");
        };
        assert!(
            !state.flight_path.is_empty(),
            "the projectile was not fired"
        );
        assert_eq!(state.flight_path_end, [300.0, 0.0, 0.0]);
        // `projectileFireAtObjectOrPosition` uses the weapon template for the
        // flight path only. Retail's dumb projectile keeps the constructor's
        // null detonation weapon, so it does no weapon damage on arrival;
        // only `projectileLaunchAtObjectOrPosition` arms it.
        assert_eq!(state.detonation_weapon, None);
        // The in-place fire leaves the projectile unlaunched and without a
        // lifespan; only its flight path changes.
        assert_eq!(state.launcher, INVALID_ID);
        assert_eq!(state.lifespan_frame, 0);
        assert_eq!(list.objects[projectile].experience_sink, INVALID_ID);
    });
}
