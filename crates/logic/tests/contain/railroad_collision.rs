// `RailroadBehavior::onCollide`: carriages only shove, locomotives run over.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::physics::{self, Physics};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::railroad::{ConductorState, Railroad};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object RailTarget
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
  Behavior = PhysicsBehavior ModuleTag_Physics
    AllowBouncing = No
    AllowCollideForce = No
  End
End
Object RailCarriage
  KindOf = VEHICLE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = RailroadBehavior ModuleTag_Railroad
    IsLocomotive = No
    KillSpeedMin = 10.0
    RunningGarrisonSpeedMax = 1.0
    SpeedMax = 20.0
  End
End
Object RailLocomotive
  KindOf = VEHICLE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = RailroadBehavior ModuleTag_Railroad
    IsLocomotive = Yes
    KillSpeedMin = 10.0
    RunningGarrisonSpeedMax = 1.0
    SpeedMax = 20.0
  End
End
";

/// The three flags EA sets only once an impact has added its velocity.
const IMPACT_FLAGS: u32 =
    physics::ALLOW_TO_FALL | physics::ALLOW_BOUNCE | physics::APPLY_FRICTION2D_WHEN_AIRBORNE;

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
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

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn railroad_state(list: &mut ObjectList, object: usize) -> &mut Railroad {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Railroad(_)))
        .expect("a RailroadBehavior");
    let ModuleState::Railroad(r) = &mut list.objects[object].modules[module].state else {
        unreachable!("a RailroadBehavior");
    };
    r
}

fn physics_state(list: &ObjectList, object: usize) -> &Physics {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a PhysicsBehavior");
    let ModuleState::Physics(p) = &list.objects[object].modules[module].state else {
        unreachable!("a PhysicsBehavior");
    };
    p
}

/// A car pulled free of the wings, in `state` at `speed`.
fn set_moving(list: &mut ObjectList, rail: usize, state: ConductorState, speed: f32) {
    let r = railroad_state(list, rail);
    r.waiting_in_wings = false;
    r.end_of_line = false;
    r.conductor_state = state;
    r.pull.speed = speed;
}

/// The carriage and the target at 100 and 105, so their radius-5 spheres
/// overlap by 5 and the shove is (5 + 5 - 5 + 1) / 4.
fn touching_pair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    rail_template: &[u8],
) -> (usize, usize) {
    let rail_template = template(ctx, rail_template);
    let target_template = template(ctx, b"RailTarget");
    let rail = new_object(list, ctx, rail_template, None, 0).unwrap();
    let target = new_object(list, ctx, target_template, None, 0).unwrap();
    list.objects[rail].position = [100.0, 100.0, 0.0];
    list.objects[target].position = [105.0, 100.0, 0.0];
    (rail, target)
}

const SHOVED: [f32; 3] = [106.5, 100.0, 0.0];

#[test]
fn a_coupled_carriage_shoves_without_killing_or_flinging_a_vehicle() {
    with_game(|list, ctx| {
        let (carriage, target) = touching_pair(list, ctx, b"RailCarriage");
        assert!(!railroad_state(list, carriage).is_locomotive);
        // Well over the kill speed, but a carriage never runs anything over.
        set_moving(list, carriage, ConductorState::Accelerate, 20.0);
        let before = physics_state(list, target);
        let (flags, vel) = (before.flags, before.vel);

        partition::update(list, ctx).unwrap();

        assert_eq!(body::health(&list.objects[target]), 100.0);
        assert!(!list.objects[target].effectively_dead);
        assert_eq!(list.objects[target].position, SHOVED);
        let after = physics_state(list, target);
        assert_eq!(after.flags, flags);
        assert_eq!(after.flags & IMPACT_FLAGS, 0);
        assert_eq!(after.vel, vel);
        assert_eq!(
            (after.pitch_rate, after.yaw_rate, after.roll_rate),
            (0.0, 0.0, 0.0)
        );
    });
}

#[test]
fn a_locomotive_running_over_a_vehicle_kills_lifts_and_flings_it() {
    with_game(|list, ctx| {
        let (locomotive, target) = touching_pair(list, ctx, b"RailLocomotive");
        assert!(railroad_state(list, locomotive).is_locomotive);
        set_moving(list, locomotive, ConductorState::Accelerate, 20.0);
        let before = physics_state(list, target);
        assert_eq!(before.flags & IMPACT_FLAGS, 0);

        partition::update(list, ctx).unwrap();

        assert!(list.objects[target].effectively_dead);
        assert_eq!(body::health(&list.objects[target]), 0.0);
        // The heft lifts it two above the ground.
        assert_eq!(list.objects[target].position, [106.5, 100.0, 2.0]);
        let after = physics_state(list, target);
        assert_eq!(after.flags & IMPACT_FLAGS, IMPACT_FLAGS);
        assert_ne!(after.vel, [0.0; 3]);
        assert_ne!(
            (after.pitch_rate, after.yaw_rate, after.roll_rate),
            (0.0, 0.0, 0.0)
        );
    });
}

#[test]
fn a_locomotive_waiting_at_a_station_only_shoves() {
    with_game(|list, ctx| {
        let (locomotive, target) = touching_pair(list, ctx, b"RailLocomotive");
        set_moving(list, locomotive, ConductorState::WaitAtStation, 20.0);
        let before = physics_state(list, target);
        let (flags, vel) = (before.flags, before.vel);

        partition::update(list, ctx).unwrap();

        assert_eq!(body::health(&list.objects[target]), 100.0);
        assert!(!list.objects[target].effectively_dead);
        assert_eq!(list.objects[target].position, SHOVED);
        let after = physics_state(list, target);
        assert_eq!(after.flags, flags);
        assert_eq!(after.flags & IMPACT_FLAGS, 0);
        assert_eq!(after.vel, vel);
        assert_eq!(
            (after.pitch_rate, after.yaw_rate, after.roll_rate),
            (0.0, 0.0, 0.0)
        );
    });
}

#[test]
fn a_moving_locomotive_below_kill_speed_crushes_and_lifts() {
    with_game(|list, ctx| {
        let (locomotive, target) = touching_pair(list, ctx, b"RailLocomotive");
        set_moving(list, locomotive, ConductorState::Accelerate, 5.0);

        partition::update(list, ctx).unwrap();

        // Speed times 10, not the absolute death over `KillSpeedMin`.
        assert_eq!(body::health(&list.objects[target]), 50.0);
        assert!(!list.objects[target].effectively_dead);
        assert_eq!(list.objects[target].position, [106.5, 100.0, 2.0]);
        let after = physics_state(list, target);
        assert_eq!(after.flags & IMPACT_FLAGS, IMPACT_FLAGS);
        assert_ne!(after.vel, [0.0; 3]);
    });
}

#[test]
fn a_carriage_below_the_kill_speed_deals_no_crush_damage() {
    with_game(|list, ctx| {
        let (carriage, target) = touching_pair(list, ctx, b"RailCarriage");
        set_moving(list, carriage, ConductorState::Accelerate, 5.0);
        let before = physics_state(list, target);
        let (flags, vel) = (before.flags, before.vel);

        partition::update(list, ctx).unwrap();

        assert_eq!(body::health(&list.objects[target]), 100.0);
        assert!(!list.objects[target].effectively_dead);
        assert_eq!(list.objects[target].position, SHOVED);
        let after = physics_state(list, target);
        assert_eq!(after.flags, flags);
        assert_eq!(after.flags & IMPACT_FLAGS, 0);
        assert_eq!(after.vel, vel);
    });
}
