//! `EMPUpdate::doDisableAttack` and `Object::setDisabledUntil` through a
//! real INI and the object lifecycle. The EMP object uses the retail
//! `EMPPulseEffectSpheroid` values: a 500 ms life (15 frames), a 300 ms
//! start fade (9 frames), a 5000 ms disable (150 frames), a 10 unit
//! radius, and it spares its controller's structures.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::EmpUpdateModuleData;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleKind, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::properties::{clear_disabled, set_disabled_until, update_emp, DISABLED_HELD};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `DISABLED_EMP`.
const DISABLED_EMP: usize = 2;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
SpecialPower SubdualPower
  ReloadTime = 1000
End
Object EmpPulse
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = EMPUpdate ModuleTag_EMP
    Lifetime = 500
    StartFadeTime = 300
    DisabledDuration = 5000
    EffectRadius = 10
    TargetScaleMin = 6
    TargetScaleMax = 7
    DoesNotAffectMyOwnBuildings = Yes
  End
  Geometry = SPHERE
  GeometryMajorRadius = 2
End
Object EnemyVehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object FactionStructure
  KindOf = STRUCTURE IMMOBILE FS_FACTORY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 10
End
Object PowerStructure
  KindOf = STRUCTURE IMMOBILE FS_POWER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 10
End
Object CivilianStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 10
End
Object Aircraft
  KindOf = AIRCRAFT VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HardenedAircraft
  KindOf = AIRCRAFT VEHICLE EMP_HARDENED
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Producer
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HeldOverlord
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SubdualPower
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object Rider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object StingerSite
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = StingerSoldier
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object StingerSoldier
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = (0..players.player_count)
        .find(|&p| p != human && p != 0)
        .expect("a computer player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    ctx.players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    ctx.players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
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

fn emp_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Emp { .. }))
        .expect("an EMP update module")
}

fn emp_data(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> EmpUpdateModuleData {
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        panic!("an EMP update module is a behavior");
    };
    let nugget = &ctx.things.templates[list.objects[object].template].behavior_modules[i];
    match &ctx.things.module_data[nugget.data].data {
        ModuleData::EMPUpdate(data) => data.clone(),
        _ => panic!("EMPUpdateModuleData"),
    }
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn disabled_until(list: &ObjectList, object: usize) -> Option<u32> {
    (list.objects[object].disabled_mask & (1 << DISABLED_EMP) != 0)
        .then_some(list.objects[object].disabled_till_frame[DISABLED_EMP])
}

fn enter_container(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter the container");
}

fn spawn_ids(list: &ObjectList, object: usize) -> Vec<u32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

#[test]
fn the_retail_pulse_waits_for_its_fade_then_spares_its_own_and_civilian_buildings() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let neutral_team = ctx.players.players[0].default_team.unwrap();
        let emp = spawn(list, ctx, b"EmpPulse", own_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(list, ctx, b"EnemyVehicle", enemy_team, [105.0, 100.0, 0.0]);
        let enemy_building = spawn(
            list,
            ctx,
            b"FactionStructure",
            enemy_team,
            [100.0, 105.0, 0.0],
        );
        let own_building = spawn(list, ctx, b"FactionStructure", own_team, [95.0, 100.0, 0.0]);
        // `FS_POWER` is not part of `KINDOFMASK_FS`, so an enemy one is
        // not a faction structure for the blast.
        let power = spawn(
            list,
            ctx,
            b"PowerStructure",
            enemy_team,
            [108.0, 100.0, 0.0],
        );
        let civilian = spawn(
            list,
            ctx,
            b"CivilianStructure",
            neutral_team,
            [100.0, 95.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        let module = emp_module(list, emp);
        let ModuleState::Emp {
            current_scale,
            die_frame,
            tint_env_play_frame,
            tint_env_fade_frames,
            target_scale,
        } = list.objects[emp].modules[module].state
        else {
            unreachable!("an EMP update module");
        };
        assert_eq!(current_scale, 1.0);
        assert_eq!(die_frame, 15);
        assert_eq!(tint_env_play_frame, 9);
        assert_eq!(tint_env_fade_frames, 6);
        assert!((6.0..=7.0).contains(&target_scale));
        let data = emp_data(list, ctx, emp, module);

        ctx.frame = 8;
        update_emp(list, ctx, emp, module, &data).unwrap();
        for object in [vehicle, enemy_building, own_building, power, civilian] {
            assert_eq!(disabled_until(list, object), None);
        }

        ctx.frame = 9;
        let random_before = ctx.random.clone();
        update_emp(list, ctx, emp, module, &data).unwrap();
        assert_eq!(disabled_until(list, vehicle), Some(159));
        assert_eq!(disabled_until(list, enemy_building), Some(159));
        assert_eq!(disabled_until(list, own_building), None);
        assert_eq!(disabled_until(list, power), None);
        assert_eq!(disabled_until(list, civilian), None);
        assert_eq!(disabled_until(list, emp), None);
        // The stock pulse names no disable particle system, so the blast
        // makes no logic random draws.
        assert_eq!(*ctx.random, random_before);

        ctx.frame = 15;
        update_emp(list, ctx, emp, module, &data).unwrap();
        assert!(list.objects[emp].effectively_dead);
    });
}

#[test]
fn a_disable_particle_system_consumes_the_logic_draws_without_making_particles() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let emp = spawn(list, ctx, b"EmpPulse", own_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(list, ctx, b"EnemyVehicle", enemy_team, [105.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let module = emp_module(list, emp);
        let mut data = emp_data(list, ctx, emp, module);
        data.disable_fx_particle_system = b"EMPPulseEffect".to_vec();
        let geometry = list.objects[vehicle].geometry;
        let height = iron_dunes_logic::collide::max_height_above_position(&geometry);
        assert_eq!((geometry.major_radius, height), (4.0, 8.0));
        let volume = std::f32::consts::PI
            * (geometry.major_radius * geometry.major_radius)
            * height.min(10.0);
        let emitters = ((data.sparks_per_cubic_foot * volume).ceil() as i32).max(15);
        assert_eq!(emitters, 15);

        // `makeRandomOffsetWithinFootprint` rejection-samples a circle,
        // then the height and initial-delay draws follow each emitter.
        let mut expected = ctx.random.clone();
        for _ in 0..emitters {
            loop {
                let x = expected.real_f32(-geometry.major_radius, geometry.major_radius);
                let y = expected.real_f32(-geometry.major_radius, geometry.major_radius);
                if x * x + y * y <= geometry.major_radius * geometry.major_radius {
                    break;
                }
            }
            expected.inclusive_i32(3, height as i32);
            expected.inclusive_i32(1, 100);
        }

        ctx.frame = 9;
        update_emp(list, ctx, emp, module, &data).unwrap();
        assert_eq!(disabled_until(list, vehicle), Some(159));
        assert_eq!(*ctx.random, expected);
    });
}

#[test]
fn only_airborne_targets_are_hit_and_hardened_aircraft_are_spared() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let producer = spawn(list, ctx, b"Producer", own_team, [80.0, 100.0, 0.0]);
        let emp = spawn(list, ctx, b"EmpPulse", own_team, [100.0, 100.0, 0.0]);
        let aircraft = spawn(list, ctx, b"Aircraft", enemy_team, [103.0, 100.0, 0.0]);
        let hardened = spawn(
            list,
            ctx,
            b"HardenedAircraft",
            enemy_team,
            [100.0, 103.0, 0.0],
        );
        let ground = spawn(list, ctx, b"EnemyVehicle", enemy_team, [100.0, 97.0, 0.0]);
        for object in [aircraft, hardened] {
            list.objects[object].status |= status_bit("AIRBORNE_TARGET");
        }
        list.objects[emp].producer = list.objects[producer].id;
        let aircraft_id = list.objects[aircraft].id;
        let producer_ai = ai_module(list, producer);
        let ModuleState::Ai(ai) = &mut list.objects[producer].modules[producer_ai].state else {
            unreachable!("an AI module");
        };
        ai.current_victim = aircraft_id;
        partition::update(list, ctx).unwrap();

        let module = emp_module(list, emp);
        let data = emp_data(list, ctx, emp, module);
        ctx.frame = 9;
        update_emp(list, ctx, emp, module, &data).unwrap();

        assert!(list.objects[aircraft].effectively_dead);
        assert!(!list.objects[hardened].effectively_dead);
        assert_eq!(disabled_until(list, hardened), None);
        // The blast is limited to airborne targets, so the ground vehicle
        // is not disabled even though it is in range.
        assert!(!list.objects[ground].effectively_dead);
        assert_eq!(disabled_until(list, ground), None);
    });
}

#[test]
fn a_rider_and_a_spawners_slaves_take_the_same_disabled_frame() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let overlord = spawn(list, ctx, b"HeldOverlord", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", team, [120.0, 100.0, 0.0]);
        enter_container(list, ctx, overlord, rider);
        clear_disabled(list, rider, DISABLED_HELD, ctx);
        assert_eq!(list.objects[rider].contained_by, Some(overlord));

        let rider_frame = ctx.frame + 50;
        set_disabled_until(list, ctx, overlord, DISABLED_EMP, rider_frame).unwrap();
        assert_eq!(
            list.objects[overlord].disabled_till_frame[DISABLED_EMP],
            rider_frame
        );
        assert_eq!(
            list.objects[rider].disabled_till_frame[DISABLED_EMP],
            rider_frame
        );
        assert_ne!(list.objects[rider].disabled_mask & (1 << DISABLED_EMP), 0);

        let spawner = spawn(list, ctx, b"StingerSite", team, [200.0, 200.0, 0.0]);
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            if !spawn_ids(list, spawner).is_empty() {
                break;
            }
        }
        let slaves: Vec<usize> = spawn_ids(list, spawner)
            .into_iter()
            .filter_map(|id| list.find(id))
            .collect();
        assert!(!slaves.is_empty(), "the spawner made a live slave");

        let slave_frame = ctx.frame + 70;
        set_disabled_until(list, ctx, spawner, DISABLED_EMP, slave_frame).unwrap();
        assert_eq!(
            list.objects[spawner].disabled_till_frame[DISABLED_EMP],
            slave_frame
        );
        for &slave in &slaves {
            assert_eq!(
                list.objects[slave].disabled_till_frame[DISABLED_EMP],
                slave_frame
            );
            assert_ne!(list.objects[slave].disabled_mask & (1 << DISABLED_EMP), 0);
        }
    });
}

#[test]
fn an_allied_vehicle_is_spared_when_the_pulse_rejects_allies() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let emp = spawn(list, ctx, b"EmpPulse", team, [100.0, 100.0, 0.0]);
        let ally = spawn(list, ctx, b"EnemyVehicle", team, [103.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let module = emp_module(list, emp);
        let mut data = emp_data(list, ctx, emp, module);
        // `WEAPON_AFFECTS_ALLIES`.
        data.reject_mask |= 1 << 1;
        ctx.frame = 9;
        update_emp(list, ctx, emp, module, &data).unwrap();

        assert_eq!(disabled_until(list, ally), None);
    });
}

#[test]
fn a_ground_vehicle_stays_disabled_without_an_airborne_victim() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let emp = spawn(list, ctx, b"EmpPulse", own_team, [100.0, 100.0, 0.0]);
        let ground = spawn(list, ctx, b"EnemyVehicle", enemy_team, [103.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let module = emp_module(list, emp);
        let data = emp_data(list, ctx, emp, module);
        ctx.frame = 9;
        update_emp(list, ctx, emp, module, &data).unwrap();

        assert_eq!(disabled_until(list, ground), Some(159));
    });
}

#[test]
fn an_airborne_intended_victim_outside_the_radius_is_still_disabled() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let producer = spawn(list, ctx, b"Producer", own_team, [80.0, 100.0, 0.0]);
        let emp = spawn(list, ctx, b"EmpPulse", own_team, [100.0, 100.0, 0.0]);
        // Outside the 10 unit radius but within the 40 unit fallback.
        let aircraft = spawn(
            list,
            ctx,
            b"Aircraft",
            enemy_team,
            [100.0 + 30.0, 100.0, 0.0],
        );
        list.objects[aircraft].status |= status_bit("AIRBORNE_TARGET");
        list.objects[emp].producer = list.objects[producer].id;
        let aircraft_id = list.objects[aircraft].id;
        let producer_ai = ai_module(list, producer);
        let ModuleState::Ai(ai) = &mut list.objects[producer].modules[producer_ai].state else {
            unreachable!("an AI module");
        };
        ai.current_victim = aircraft_id;
        partition::update(list, ctx).unwrap();

        let module = emp_module(list, emp);
        let data = emp_data(list, ctx, emp, module);
        ctx.frame = 9;
        update_emp(list, ctx, emp, module, &data).unwrap();

        assert!(!list.objects[aircraft].effectively_dead);
        assert_eq!(disabled_until(list, aircraft), Some(159));
    });
}
