// `PhysicsBehavior::onCollide`'s force (`reference/ea-PhysicsUpdate.cpp:1165-1425`)
// and `PhysicsBehavior::update`'s free-fall disable (`:787-805`, `:897-902`).
// The collision force is between geometry centers, in 3D above the terrain
// or in 2D on it; a parachuting object jammed against something immobile is
// moved out of it and scrubbed, and a vehicle falling into a structure is
// destroyed. Freefall is entered by `ParachuteContain::onDie`
// (`reference/ea-ParachuteContain.cpp:656-670`) and disables the object
// with `DISABLED_FREEFALL` until it lands. A braking object keeps moving
// in z unless it is KINDOF_PROJECTILE (`:673-687`), whatever its modules.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::physics::{Physics, IS_IN_FREEFALL};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `OBJECT_STATUS_PARACHUTING`.
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
/// `OBJECT_STATUS_BRAKING`.
const OBJECT_STATUS_BRAKING: u128 = 1 << 15;
/// `DISABLED_FREEFALL`.
const DISABLED_FREEFALL: u32 = 1 << 7;
/// `INVALID_VEL_MAG`.
const INVALID_VEL_MAG: f32 = -1.0;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Body
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object Wall
  KindOf = STRUCTURE IMMOBILE
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object Rider
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object Carrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Locomotor BombLocomotor
  Surfaces = AIR
  Speed = 120
  Acceleration = 120
  Braking = 120
  TurnRate = 90
  Appearance = THRUST
End
Object FlyingBomb
  KindOf = BALLISTIC_MISSILE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = MissileAIUpdate ModuleTag_Missile
    InitialVelocity = 50
  End
  Locomotor = SET_NORMAL BombLocomotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object Shell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = MissileAIUpdate ModuleTag_Missile
    InitialVelocity = 50
  End
  Locomotor = SET_NORMAL BombLocomotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object GarrisonCarrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 1
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let mut dict = Dict::default();
    dict.set(
        keys.name_to_key(b"playerName"),
        DictValue::AsciiString("".into()),
    );
    dict.set(
        keys.name_to_key(b"playerFaction"),
        DictValue::AsciiString("FactionAmerica".into()),
    );
    sides.sides.push(SidesInfo {
        dict,
        ..SidesInfo::default()
    });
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
        width: 40,
        height: 40,
        data: vec![0; 40 * 40],
        boundaries: vec![(39, 39)],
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

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    // These tests measure `PhysicsBehavior::onCollide`'s force in the first
    // update after setup; the constructor wakes physics for the next frame
    // (`reference/ea-PhysicsUpdate.cpp:72,234-236`), so pull that wake back
    // to the creation frame here.
    if let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
    {
        list.sleepy_updates.set_wake_frame(
            &mut list.objects,
            iron_dunes_logic::update::UpdateRef { object, module },
            ctx.frame,
            0,
            iron_dunes_logic::update::Phase::Physics,
        );
    }
    object
}

fn physics_state(list: &ObjectList, object: usize) -> &Physics {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module");
    let ModuleState::Physics(p) = &list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p
}

fn physics_state_mut(list: &mut ObjectList, object: usize) -> &mut Physics {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module");
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p
}

#[test]
fn a_collision_force_pushes_two_overlapping_objects_apart() {
    with_game(|list, ctx| {
        // 2D on the ground: radii 5 + 5, centers 8 apart, so the overlap is
        // 2. `factor = -overlap`, and the force `[-2, 0]` over the mass 10
        // is an acceleration of `-0.2` (PhysicsUpdate.cpp:1399-1423).
        let pusher = spawn(list, ctx, b"Body", [100.0, 100.0, 0.0]);
        let other = spawn(list, ctx, b"Body", [108.0, 100.0, 0.0]);
        update_objects(list, ctx).unwrap();
        assert_eq!(physics_state(list, pusher).accel, [-0.2, 0.0, 0.0]);
        assert_eq!(physics_state(list, other).accel, [0.2, 0.0, 0.0]);
    });
}

#[test]
fn an_immobile_object_bounces_the_collider_by_speed_mass_and_stiffness() {
    with_game(|list, ctx| {
        let rammer = spawn(list, ctx, b"Body", [100.0, 100.0, 50.0]);
        let _wall = spawn(list, ctx, b"Wall", [108.0, 100.0, 50.0]);
        // Braking keeps the collision at the centres the force is derived
        // from instead of passing through the wall in this one update.
        list.objects[rammer].status |= OBJECT_STATUS_BRAKING;
        {
            let p = physics_state_mut(list, rammer);
            p.vel = [10.0, 0.0, 0.0];
            p.vel_mag = INVALID_VEL_MAG;
            p.accel[2] = 1.0;
        }
        update_objects(list, ctx).unwrap();
        // MAG 10, mass 10 and the default structure stiffness 0.5 give
        // `factor = -50`; the velocity is stopped first, and the force over
        // the mass is `[-5, 0, 0]` (PhysicsUpdate.cpp:1360-1407, 1419).
        let p = physics_state(list, rammer);
        assert_eq!(p.vel, [0.0, 0.0, 0.0]);
        assert_eq!(p.vel_mag, INVALID_VEL_MAG);
        assert_eq!(p.accel, [-5.0, 0.0, 0.0]);
    });
}

#[test]
fn a_loaded_transport_bounces_by_its_whole_mass() {
    with_game(|list, ctx| {
        let carrier = spawn(list, ctx, b"Carrier", [100.0, 100.0, 50.0]);
        let rider = spawn(list, ctx, b"Rider", [100.0, 100.0, 50.0]);
        let _wall = spawn(list, ctx, b"Wall", [108.0, 100.0, 50.0]);
        list.set_contained_by(rider, Some(carrier));
        let module = list.objects[carrier]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .expect("a transport module");
        let ModuleState::Transport(contain) = &mut list.objects[carrier].modules[module].state
        else {
            unreachable!("a transport module")
        };
        contain.contained.push(rider);
        list.objects[carrier].status |= OBJECT_STATUS_BRAKING;
        {
            let p = physics_state_mut(list, carrier);
            p.vel = [10.0, 0.0, 0.0];
            p.vel_mag = INVALID_VEL_MAG;
            p.accel[2] = 1.0;
        }
        update_objects(list, ctx).unwrap();
        // `getMass` is the 10 of the carrier plus the 10 of its rider:
        // `factor = -10 * 20 * 0.5 = -100`, and `applyForce` divides by the
        // same 20 (PhysicsUpdate.cpp:1097-1104, 1375, 1419).
        assert_eq!(physics_state(list, carrier).accel, [-5.0, 0.0, 0.0]);
    });
}

#[test]
fn a_garrison_bounces_by_its_whole_mass_too() {
    with_game(|list, ctx| {
        // `OpenContain::getContainedItemsMass` does not care whether the
        // contain is a transport or a garrison, and GarrisonContain has no
        // override of it (reference/ea-OpenContain.cpp:767-778).
        let carrier = spawn(list, ctx, b"GarrisonCarrier", [100.0, 100.0, 50.0]);
        let rider = spawn(list, ctx, b"Rider", [100.0, 100.0, 50.0]);
        let _wall = spawn(list, ctx, b"Wall", [108.0, 100.0, 50.0]);
        list.set_contained_by(rider, Some(carrier));
        let module = list.objects[carrier]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .expect("a garrison module");
        let ModuleState::Garrison(state) = &mut list.objects[carrier].modules[module].state else {
            unreachable!("a garrison module")
        };
        state.contain.contained.push(rider);
        list.objects[carrier].status |= OBJECT_STATUS_BRAKING;
        {
            let p = physics_state_mut(list, carrier);
            p.vel = [10.0, 0.0, 0.0];
            p.vel_mag = INVALID_VEL_MAG;
            p.accel[2] = 1.0;
        }
        update_objects(list, ctx).unwrap();
        // The 10 of the carrier plus the 10 of its rider: `-10 * 20 * 0.5`
        // over the same 20 is `-5`.
        assert_eq!(physics_state(list, carrier).accel, [-5.0, 0.0, 0.0]);
    });
}

#[test]
fn a_parachuting_object_is_jammed_out_of_an_immobile_one() {
    with_game(|list, ctx| {
        let chute = spawn(list, ctx, b"Body", [100.0, 100.0, 0.0]);
        let _wall = spawn(list, ctx, b"Wall", [104.0, 100.0, 0.0]);
        list.objects[chute].status |= OBJECT_STATUS_PARACHUTING | OBJECT_STATUS_BRAKING;
        physics_state_mut(list, chute).vel = [10.0, 0.0, 0.0];
        update_objects(list, ctx).unwrap();
        // The outermost container is pushed out by a tenth of the bounding
        // radius along the collision direction: 0.5 back from x = 100. The
        // 2D velocity is scrubbed (PhysicsUpdate.cpp:1340-1360).
        let p = physics_state(list, chute);
        assert!((list.objects[chute].position[0] - 99.5).abs() < 1e-4);
        assert_eq!([p.vel[0], p.vel[1]], [0.0, 0.0]);
        assert_eq!(p.vel_mag, INVALID_VEL_MAG);
    });
}

#[test]
fn a_vehicle_falling_into_a_structure_is_destroyed() {
    with_game(|list, ctx| {
        // The vehicle's center is 10, the structure's 5: delta.z is negative,
        // and the vehicle's position is above the default rubble height, so
        // the structure branch destroys it (PhysicsUpdate.cpp:1373-1395).
        let faller = spawn(list, ctx, b"Body", [100.0, 100.0, 5.0]);
        let wall = spawn(list, ctx, b"Wall", [100.0, 100.0, 0.0]);
        let faller_id = list.objects[faller].id;
        update_objects(list, ctx).unwrap();
        assert!(list.find(faller_id).is_none(), "the vehicle was destroyed");
        assert!(list.find(list.objects[wall].id).is_some());
    });
}

#[test]
fn entering_freefall_disables_the_object_until_it_lands() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, b"Body", [100.0, 100.0, 300.0]);
        {
            let p = physics_state_mut(list, object);
            p.flags |= IS_IN_FREEFALL;
            p.vel = [0.0, 0.0, -1.0];
        }
        update_objects(list, ctx).unwrap();
        assert_ne!(
            list.objects[object].disabled_mask & DISABLED_FREEFALL,
            0,
            "above the ground, `IS_IN_FREEFALL` sets `DISABLED_FREEFALL`"
        );
        let freefall = iron_dunes_logic::art::condition_bit("FREEFALL");
        assert_ne!(
            list.objects[object].module_conditions & freefall,
            0,
            "and `MODELCONDITION_FREEFALL` (PhysicsUpdate.cpp:787-791)"
        );
        assert!(list.objects[object].position[2] < 300.0);

        // Set it down and stop it so the landing does not hurt; the flag and
        // the disabledness clear together (PhysicsUpdate.cpp:897-902).
        set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
        physics_state_mut(list, object).vel = [0.0; 3];
        update_objects(list, ctx).unwrap();
        assert_eq!(physics_state(list, object).flags & IS_IN_FREEFALL, 0);
        assert_eq!(
            list.objects[object].disabled_mask & DISABLED_FREEFALL,
            0,
            "landing clears `DISABLED_FREEFALL`"
        );
        assert_eq!(list.objects[object].module_conditions & freefall, 0);
    });
}

#[test]
fn a_braking_missile_without_the_projectile_kind_still_moves_in_z() {
    with_game(|list, ctx| {
        // ShockWave's V1FlyingBomb is a MissileAIUpdate object of KindOf
        // BALLISTIC_MISSILE AIRCRAFT: braking, it keeps its x and y but
        // falls by its z velocity, and only a KINDOF_PROJECTILE stays put.
        let bomb = spawn(list, ctx, b"FlyingBomb", [100.0, 100.0, 300.0]);
        let shell = spawn(list, ctx, b"Shell", [200.0, 200.0, 300.0]);
        for object in [bomb, shell] {
            list.objects[object].status |= OBJECT_STATUS_BRAKING;
            physics_state_mut(list, object).vel = [-6.0, -2.0, -3.0];
        }
        update_objects(list, ctx).unwrap();
        let bomb_pos = list.objects[bomb].position;
        assert_eq!([bomb_pos[0], bomb_pos[1]], [100.0, 100.0]);
        assert!(
            bomb_pos[2] < 300.0,
            "the bomb fell by its z velocity, not held as a projectile: {bomb_pos:?}"
        );
        assert_eq!(list.objects[shell].position, [200.0, 200.0, 300.0]);
    });
}
