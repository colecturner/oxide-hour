// `NeutronMissileUpdate`: its module data and constructed state, the
// launch-through-weapon attach, the first update's turn "on end", the
// special-speed height, and a ground detonation whose slow death blasts the
// target. The stock values are from
// target/ini_dump/Data_INI_Object_weaponobjects.ini:1843-1865 and the
// module's parser is `crates/game-data/src/module/superweapon.rs`.
//
// Every test goes through the real parser, object constructor and either
// `Weapon::fireWeapon` or `GameLogic`'s frame loop.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::fields::{RADS_PER_DEGREE, SECONDS_PER_LOGICFRAME_REAL};
use iron_dunes_data::module::{ModuleData, NeutronMissileUpdateModuleData};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::missile::{NeutronMissile, NeutronMissileState};
use iron_dunes_logic::body::{health, BodyGlobals};
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::fire_weapon_at_object;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `OBJECT_STATUS_NO_COLLISIONS`.
const NO_COLLISIONS: u128 = 1 << 5;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponNeutronMissile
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
Weapon NeutronDeathLauncher
  AttackRange = 1000.0
  PrimaryDamage = 100.0
  DelayBetweenShots = 1
  ClipSize = 0
  AutoReloadsClip = No
  ProjectileObject = NeutronMissileDeath
  WeaponSpeed = 100.0
End
Object NeutronShooter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY NeutronLauncher
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 8
End
Object NeutronDeathShooter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY NeutronDeathLauncher
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 8
End
Object TestTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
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
Object NeutronMissileDeath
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
    SpecialJitterDistance = 0
  End
  Behavior = NeutronMissileSlowDeathBehavior ModuleTag_Death
    DestructionDelay = 3501
    Blast1Enabled = Yes
    Blast1Delay = 0
    Blast1ScorchDelay = 0
    Blast1InnerRadius = 50
    Blast1OuterRadius = 50
    Blast1MaxDamage = 10
    Blast1MinDamage = 10
    Blast1ToppleSpeed = 0
    Blast1PushForce = 0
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

/// The object's `NeutronMissileUpdate` module and parsed data.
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

fn neutron_state(list: &ObjectList, object: usize, module: usize) -> &NeutronMissile {
    let ModuleState::NeutronMissile(state) = &list.objects[object].modules[module].state else {
        panic!("a neutron missile's flight state");
    };
    state
}

/// The missile the weapon made, in creation order.
fn fired_missile(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<usize> {
    let wanted = ctx.things.find_index(name)?;
    list.objects
        .iter()
        .position(|object| object.template == wanted)
}

fn close(a: f32, b: f32, epsilon: f32) -> bool {
    (a - b).abs() <= epsilon
}

#[test]
fn the_parsed_data_and_constructed_state_come_from_the_missiles_ini() {
    with_game(|list, ctx| {
        let missile = spawn(list, ctx, b"NeutronMissile", [0.0, 0.0, 0.0]);
        let (module, data) = neutron_module(list, ctx, missile);
        assert_eq!(data.initial_dist, 300.0);
        assert_eq!(
            data.max_turn_rate,
            7200.0 * (SECONDS_PER_LOGICFRAME_REAL * RADS_PER_DEGREE),
            "MaxTurnRate is degrees per second per frame in radians"
        );
        assert_eq!(data.forward_damping, 0.1);
        assert_eq!(data.relative_speed, 2.0);
        assert_eq!(data.target_from_directly_above, 500.0);
        assert_eq!(data.special_accel_factor, 1.0);
        assert_eq!(data.special_speed_time, 45);
        assert_eq!(data.special_speed_height, 160.0);
        assert_eq!(data.special_jitter_distance, 0.4);
        assert_eq!(data.launch_fx, None);
        assert_eq!(data.ignition_fx, None);
        assert_eq!(data.delivery_decal_radius, 0.0);

        let state = neutron_state(list, missile, module);
        assert_eq!(state.state, NeutronMissileState::Prelaunch);
        assert_eq!(state.state_timestamp, 0);
        assert_eq!(state.launcher, INVALID_ID);
        assert_eq!(state.target_pos, [0.0; 3]);
        assert_eq!(state.intermed_pos, [0.0; 3]);
        assert_eq!(state.accel, [0.0; 3]);
        assert_eq!(state.vel, [0.0; 3]);
        assert!(!state.is_launched);
        assert!(!state.is_armed);
        assert_eq!(state.no_turn_dist_left, 300.0);
        assert!(state.reached_intermediate_pos);
        assert_eq!(state.frame_at_launch, 0);
        assert_eq!(state.height_at_launch, 0.0);
        assert!(state.launch_transform.is_none());
        assert!(state.launch_attach.is_none());
    });
}

#[test]
fn a_weapon_launch_keeps_the_attach_and_the_first_update_turns_the_missile_on_end() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1]
            .default_team
            .expect("the human player's team");
        let shooter = spawn_on(list, ctx, b"NeutronShooter", Some(own), [123.0, 45.0, 10.0]);
        let target = spawn(list, ctx, b"TestTarget", [600.0, 0.0, 0.0]);
        partition::update(list, ctx).unwrap();

        fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();
        let missile = fired_missile(list, ctx, b"NeutronMissile").expect("a fired missile");
        let (module, _) = neutron_module(list, ctx, missile);
        {
            let state = neutron_state(list, missile, module);
            assert_eq!(state.state, NeutronMissileState::Launch);
            assert_eq!(state.launcher, list.objects[shooter].id);
            assert_eq!(state.target_pos, list.objects[target].position);
            assert_eq!(
                state.intermed_pos,
                [
                    list.objects[target].position[0],
                    list.objects[target].position[1],
                    list.objects[target].position[2] + 500.0,
                ]
            );
            assert!(!state.is_armed);
            assert!(state.launch_transform.is_none());
            assert_eq!(
                state.launch_attach,
                Some((0, 0)),
                "the slot and barrel are resolved by the first update"
            );
        }

        // The first update, on the frame after creation, is `doLaunch`:
        // at the launcher's current transform, rotated a quarter turn
        // about X, then armed.
        frame::update_objects(list, ctx).unwrap();
        frame::update_objects(list, ctx).unwrap();
        {
            let state = neutron_state(list, missile, module);
            assert_eq!(state.state, NeutronMissileState::Attack);
            assert!(state.is_armed);
            assert!(state.is_launched);
            assert!(!state.reached_intermediate_pos);
            assert_eq!(state.height_at_launch, 10.0);
            assert_eq!(state.frame_at_launch, 1);
            assert_eq!(list.objects[missile].position, [123.0, 45.0, 10.0]);
            let r = list.objects[missile].rotation.expect("a set transform");
            for (row, expected) in
                r.iter()
                    .zip([[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]])
            {
                for (value, expected) in row.iter().zip(expected) {
                    assert!(
                        close(*value, expected, 1e-5),
                        "a quarter turn about X: {r:?}"
                    );
                }
            }
        }

        // The next frame's special-speed curve: elapsed 1 of 45 puts z at
        // height + (1/45)^2 * 160 and leaves x where the launch put it.
        frame::update_objects(list, ctx).unwrap();
        let position = list.objects[missile].position;
        let expected_z = 10.0 + (1.0 / 45.0f32).powi(2) * 160.0;
        assert!(close(position[0], 123.0, 1e-5), "x: {position:?}");
        assert!(close(position[1], 45.0, 1e-5), "y: {position:?}");
        assert!(close(position[2], expected_z, 1e-4), "z: {position:?}");
        let state = neutron_state(list, missile, module);
        assert!(
            close(state.no_turn_dist_left, 300.0 - (expected_z - 10.0), 1e-4),
            "the distance flown is taken from the no-turn distance: {}",
            state.no_turn_dist_left
        );
    });
}

#[test]
fn a_ground_detonation_kills_the_missile_and_its_slow_death_blast_damages_the_target() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1]
            .default_team
            .expect("the human player's team");
        let shooter = spawn_on(
            list,
            ctx,
            b"NeutronDeathShooter",
            Some(own),
            [0.0, 0.0, 100.0],
        );
        let target = spawn(list, ctx, b"TestTarget", [130.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();
        let missile = fired_missile(list, ctx, b"NeutronMissileDeath").expect("a fired missile");
        let (module, _) = neutron_module(list, ctx, missile);

        // The first update after creation arms it; a physics missile on
        // the ground is inert until then.
        frame::update_objects(list, ctx).unwrap();
        frame::update_objects(list, ctx).unwrap();
        {
            let state = neutron_state(list, missile, module);
            assert!(state.is_armed);
            assert_eq!(state.state, NeutronMissileState::Attack);
        }

        // Put it under the target: the physics update hands the ground
        // collision to the projectile, which detonates.
        let initial_health = health(&list.objects[target]);
        // Past the special-speed curve, which would otherwise pull it back
        // up to its launch height on this update.
        ctx.frame = 50;
        set_position(list, ctx, missile, [100.0, 100.0, -1.0]).unwrap();
        frame::update_objects(list, ctx).unwrap();
        {
            let state = neutron_state(list, missile, module);
            assert_eq!(state.state, NeutronMissileState::Dead);
        }
        assert_ne!(
            list.objects[missile].status & NO_COLLISIONS,
            0,
            "a detonated neutron missile stops colliding"
        );
        assert_eq!(
            health(&list.objects[target]),
            initial_health,
            "the blast counts from the slow death's first update"
        );

        for _ in 0..4 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(
            health(&list.objects[target]),
            initial_health - 10.0,
            "Blast1's inner-radius damage"
        );
    });
}
