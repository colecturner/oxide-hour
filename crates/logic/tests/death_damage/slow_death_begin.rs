// `SlowDeathBehavior`'s begin path and the begin paths of its ported
// variants: the base's frames and initial list, the fling, a helicopter's
// spiral, a jet's crash, a neutron missile's blast timer and a battle bus's
// first death and real death. See reference/ea-SlowDeathBehavior.cpp,
// reference/ea-HelicopterSlowDeathUpdate.cpp,
// reference/ea-JetSlowDeathBehavior.cpp,
// reference/ea-NeutronMissileSlowDeathUpdate.cpp and
// reference/ea-BattleBusSlowDeathBehavior.cpp. Client FX, sounds and
// particles are omitted.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::slow_death::SlowDeathState;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `SLOW_DEATH_ACTIVATED` and `FLUNG_INTO_AIR` in
/// `reference/ea-SlowDeathBehavior.cpp`.
const SLOW_DEATH_ACTIVATED_FLAG: u32 = 1 << 0;
const FLUNG_INTO_AIR_FLAG: u32 = 1 << 2;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 10
  Acceleration = 100
  Braking = 100
  TurnRate = 180
End
Locomotor CopterRotor
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 90
End
Object Debris
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
ObjectCreationList OCL_Initial
  CreateObject
    ObjectNames = Debris
  End
End
Object Sinker
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlowDeathBehavior ModuleTag_Death
    SinkRate = 30.0
    SinkDelay = 600
    DestructionDelay = 3000
    OCL = INITIAL OCL_Initial
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Flung
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = SlowDeathBehavior ModuleTag_Death
    SinkDelay = 600
    DestructionDelay = 3000
    FlingForce = 30.0
    FlingPitch = 45
    OCL = INITIAL OCL_Initial
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Copter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = HelicopterSlowDeathBehavior ModuleTag_Death
    DestructionDelay = 300000
    SpiralOrbitTurnRate = 140.0
    SpiralOrbitForwardSpeed = 350.0
    SpiralOrbitForwardSpeedDamping = .9999
    MaxBraking = 190
    MinSelfSpin = 100
    MaxSelfSpin = 300
    SelfSpinUpdateDelay = 100
    SelfSpinUpdateAmount = 10
    FallHowFast = 12.0%
    MinBladeFlyOffDelay = 3000
    MaxBladeFlyOffDelay = 3000
    DelayFromGroundToFinalDeath = 3000
    FinalRubbleObject = CopterRubble
    SoundDeathLoop = ComancheDamagedLoop
  End
  Locomotor = SET_NORMAL CopterRotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object CopterRubble
End
Object Jet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
    AerodynamicFriction = 0.0
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000
  End
  Behavior = JetSlowDeathBehavior ModuleTag_Death
    OCLInitialDeath = OCL_Initial
    DelaySecondaryFromInitialDeath = 3000
    DelayFinalBlowUpFromHitGround = 3000
    RollRate = 0.4
    RollRateDelta = 50%
    PitchRate = 0.2
    FallHowFast = 25%
    DestructionDelay = 300000
  End
  Locomotor = SET_NORMAL CopterRotor
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Missile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = NeutronMissileSlowDeathBehavior ModuleTag_Death
    DestructionDelay = 300000
    Blast1Enabled = No
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Bus
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = BattleBusSlowDeathBehavior ModuleTag_Death
    SinkDelay = 600
    DestructionDelay = 3000
    ThrowForce = 100.0
    PercentDamageToPassengers = 50%
    EmptyHulkDestructionDelay = 1000
    OCLStartUndeath = OCL_Initial
    OCL = INITIAL OCL_Initial
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object BusRider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object UndeadBus
  KindOf = VEHICLE
  Body = UndeadBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    SecondLifeMaxHealth = 50
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
    ShockResistance = 25%
    ShockMaxYaw = 3
    ShockMaxPitch = 4
    ShockMaxRoll = 5
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = BattleBusSlowDeathBehavior ModuleTag_Death
    ThrowForce = 100.0
    PercentDamageToPassengers = 50%
    EmptyHulkDestructionDelay = 1000
    OCLStartUndeath = OCL_Initial
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    InitialPayload = BusRider 1
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn some_team(ctx: &NewObjectContext<'_>) -> usize {
    ctx.players
        .players
        .iter()
        .find_map(|p| p.default_team)
        .expect("a team")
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

fn slow_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SlowDeath(_)))
        .expect("a slow death module")
}

fn slow_state(list: &ObjectList, object: usize) -> &SlowDeathState {
    let module = slow_module(list, object);
    let ModuleState::SlowDeath(state) = &list.objects[object].modules[module].state else {
        unreachable!("a slow death module")
    };
    state
}

fn data_of<T>(
    ctx: &NewObjectContext<'_>,
    name: &[u8],
    find: impl Fn(&ModuleData) -> Option<T>,
) -> T {
    let template = template(ctx, name);
    ctx.things.templates[template]
        .behavior_modules
        .iter()
        .find_map(|n| find(&ctx.things.module_data[n.data].data))
        .expect("the module data")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI")
    };
    state
}

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

fn count(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = template(ctx, name);
    list.objects
        .iter()
        .filter(|o| o.template == template)
        .count()
}

fn lethal() -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn a_base_slow_death_begins_once_on_its_frames_with_its_initial_list() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = data_of(ctx, b"Sinker", |data| match data {
            ModuleData::SlowDeath(d) => Some(d.clone()),
            _ => None,
        });
        let object = spawn(list, ctx, b"Sinker", team, [100.0, 100.0, 0.0]);
        ctx.frame = 5;
        attempt_damage(list, ctx, object, &lethal()).unwrap();

        let state = *slow_state(list, object);
        assert_ne!(state.flags & SLOW_DEATH_ACTIVATED_FLAG, 0);
        assert_eq!(state.sink_frame, 5 + d.sink_delay);
        assert_eq!(state.destruction_frame, 5 + d.destruction_delay);
        let midpoint_low = (0.35 * d.destruction_delay as f32) as i32;
        let midpoint_high = (0.65 * d.destruction_delay as f32) as i32;
        assert!(
            (5 + midpoint_low as u32..=5 + midpoint_high as u32).contains(&state.midpoint_frame),
            "{} outside [{}, {}]",
            state.midpoint_frame,
            5 + midpoint_low as u32,
            5 + midpoint_high as u32
        );
        assert_eq!(count(list, ctx, b"Debris"), 1);

        // A second death does not begin it again or run the initial list.
        attempt_damage(list, ctx, object, &lethal()).unwrap();
        assert_eq!(count(list, ctx, b"Debris"), 1);
        assert_eq!(*slow_state(list, object), state);
    });
}

#[test]
fn a_flung_slow_death_lifts_off_and_takes_its_force_at_once() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = data_of(ctx, b"Flung", |data| match data {
            ModuleData::SlowDeath(d) => Some(d.clone()),
            _ => None,
        });
        let object = spawn(list, ctx, b"Flung", team, [100.0, 100.0, 0.0]);
        ctx.frame = 7;
        attempt_damage(list, ctx, object, &lethal()).unwrap();

        let state = *slow_state(list, object);
        assert_ne!(state.flags & SLOW_DEATH_ACTIVATED_FLAG, 0);
        assert_ne!(state.flags & FLUNG_INTO_AIR_FLAG, 0);
        // `MIN_ALTITUDE` lifts it to one above the ground at once.
        assert_eq!(list.objects[object].position[2], 1.0);
        // Its frames still come from the data, with now added.
        assert_eq!(state.sink_frame, 7 + d.sink_delay);
        assert_eq!(state.destruction_frame, 7 + d.destruction_delay);
        assert_eq!(count(list, ctx, b"Debris"), 1);

        let module = physics_module(list, object);
        let ModuleState::Physics(p) = &list.objects[object].modules[module].state else {
            unreachable!("a physics module")
        };
        let force = p.accel;
        assert!(force.iter().any(|f| f.abs() > 0.0), "{force:?}");
        assert_eq!(p.extra_bounciness, -1.0);
        assert!((p.extra_friction - -3.0 * (1.0 / 30.0)).abs() < f32::EPSILON);
        assert_ne!(p.flags & oxide_hour_logic::physics::ALLOW_TO_FALL, 0);
        assert_ne!(p.flags & oxide_hour_logic::physics::ALLOW_BOUNCE, 0);
        assert!((list.objects[object].orientation - force[1].atan2(force[0])).abs() < f32::EPSILON);
        // The drawable flails (`ea-SlowDeathBehavior.cpp:310`), which picks
        // the state the logic's pristine bones come from.
        let flailing = oxide_hour_logic::art::condition_bit("EXPLODED_FLAILING");
        assert_ne!(list.objects[object].module_conditions & flailing, 0);
    });
}

#[test]
fn a_helicopter_begins_its_spiral_at_its_least_spin_and_less_lift() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = data_of(ctx, b"Copter", |data| match data {
            ModuleData::HelicopterSlowDeath(d) => Some(d.clone()),
            _ => None,
        });
        let object = spawn(list, ctx, b"Copter", team, [100.0, 100.0, 500.0]);
        oxide_hour_logic::object::set_orientation(list, ctx, object, 1.25).unwrap();
        ctx.frame = 3;
        attempt_damage(list, ctx, object, &lethal()).unwrap();

        let state = *slow_state(list, object);
        assert_ne!(state.flags & SLOW_DEATH_ACTIVATED_FLAG, 0);
        let h = state.helicopter;
        assert_eq!(h.blade_fly_off_frame, d.max_blade_fly_off_delay as u32);
        assert_eq!(h.orbit_direction, 1);
        assert_eq!(h.forward_angle, 1.25);
        assert_eq!(h.forward_speed, d.spiral_orbit_forward_speed);
        assert_eq!(h.self_spin, d.min_self_spin);
        assert!(h.self_spin_towards_max);
        assert_eq!(h.hit_ground_frame, 0);

        let ai = ai_state(list, object);
        let current = ai.current_locomotor.expect("a current locomotor");
        let locomotor = &ai.locomotor_set.locomotors[current];
        assert_eq!(
            locomotor.max_lift,
            -ctx.minefield.gravity * (1.0 - d.fall_how_fast)
        );
        assert_eq!(locomotor.max_braking, d.max_braking);

        // Its first update spins it and counts the blade down.
        update_objects(list, ctx).unwrap();
        assert_eq!(
            slow_state(list, object).helicopter.blade_fly_off_frame,
            d.max_blade_fly_off_delay as u32 - 1
        );
        // Its AI has entered `AIDeadState`, whose `onEnter` sets `DYING`
        // (`ea-AIStates.cpp:1507`).
        let dying = oxide_hour_logic::art::condition_bit("DYING");
        assert_ne!(list.objects[object].module_conditions & dying, 0);
    });
}

/// `beginSlowDeath` starts `m_deathSound` on the copter and its landing
/// removes it (`ea-HelicopterSlowDeathUpdate.cpp:199-204, 471`), noted
/// for the client.
#[test]
fn a_helicopter_holds_its_death_sound_until_it_hits_the_ground() {
    use oxide_hour_logic::fx_events::{FxEvent, HeldSound};
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let object = spawn(list, ctx, b"Copter", team, [100.0, 100.0, 500.0]);
        let id = list.objects[object].id;
        ctx.frame = 3;
        list.fx_events.clear();
        attempt_damage(list, ctx, object, &lethal()).unwrap();
        let start = FxEvent::HeldSoundStart {
            holder: id,
            slot: HeldSound::HelicopterDeathLoop,
            event: b"ComancheDamagedLoop".to_vec(),
            object: id,
            unless_playing: false,
        };
        assert!(list.fx_events.iter().any(|e| *e == start));
        let stop = FxEvent::HeldSoundStop {
            holder: id,
            slot: HeldSound::HelicopterDeathLoop,
        };
        list.fx_events.clear();
        update_objects(list, ctx).unwrap();
        assert!(!list.fx_events.iter().any(|e| *e == stop));

        set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
        list.fx_events.clear();
        ctx.frame += 1;
        update_objects(list, ctx).unwrap();
        assert_ne!(slow_state(list, object).helicopter.hit_ground_frame, 0);
        assert!(list.fx_events.iter().any(|e| *e == stop));
    });
}

#[test]
fn a_jet_begins_its_crash_and_a_neutron_missile_begins_on_its_first_update() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let jet_data = data_of(ctx, b"Jet", |data| match data {
            ModuleData::JetSlowDeath(d) => Some(d.clone()),
            _ => None,
        });
        let jet = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 500.0]);
        ctx.frame = 4;
        attempt_damage(list, ctx, jet, &lethal()).unwrap();
        let jet_state = *slow_state(list, jet);
        assert_ne!(jet_state.flags & SLOW_DEATH_ACTIVATED_FLAG, 0);
        assert_eq!(jet_state.jet.timer_death_frame, 4);
        assert_eq!(jet_state.jet.roll_rate, jet_data.roll_rate);
        assert_eq!(count(list, ctx, b"Debris"), 1);

        let ai = ai_state(list, jet);
        let current = ai.current_locomotor.expect("a current locomotor");
        let locomotor = &ai.locomotor_set.locomotors[current];
        assert_eq!(
            locomotor.max_lift,
            -ctx.minefield.gravity * (1.0 - jet_data.fall_how_fast)
        );
        assert_eq!(locomotor.max_turn_rate, 0.0);

        let missile = spawn(list, ctx, b"Missile", team, [200.0, 100.0, 500.0]);
        ctx.frame = 9;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();
        let state = *slow_state(list, missile);
        assert_ne!(state.flags & SLOW_DEATH_ACTIVATED_FLAG, 0);
        assert_eq!(state.neutron_missile.activation_frame, 0);
        update_objects(list, ctx).unwrap();
        assert_eq!(
            slow_state(list, missile).neutron_missile.activation_frame,
            9
        );
    });
}

#[test]
fn a_battle_bus_real_death_is_the_base_slow_death() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = data_of(ctx, b"Bus", |data| match data {
            ModuleData::BattleBusSlowDeath(d) => Some(d.clone()),
            _ => None,
        });
        let object = spawn(list, ctx, b"Bus", team, [100.0, 100.0, 0.0]);
        ctx.frame = 6;
        attempt_damage(list, ctx, object, &lethal()).unwrap();

        let state = *slow_state(list, object);
        assert_ne!(state.flags & SLOW_DEATH_ACTIVATED_FLAG, 0);
        assert!(state.battle_bus.is_real_death);
        assert!(!state.battle_bus.is_in_first_death);
        assert_eq!(state.sink_frame, 6 + d.slow_death.sink_delay);
        assert_eq!(state.destruction_frame, 6 + d.slow_death.destruction_delay);
        assert_eq!(count(list, ctx, b"Debris"), 1);
    });
}

#[test]
fn a_battle_bus_first_death_throws_spins_and_hurts_its_riders() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = data_of(ctx, b"UndeadBus", |data| match data {
            ModuleData::BattleBusSlowDeath(d) => Some(d.clone()),
            _ => None,
        });
        let physics_data = data_of(ctx, b"UndeadBus", |data| match data {
            ModuleData::PhysicsBehavior(d) => Some(d.clone()),
            _ => None,
        });
        let bus = spawn(list, ctx, b"UndeadBus", team, [100.0, 100.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let rider = list
            .objects
            .iter()
            .position(|o| o.template == template(ctx, b"BusRider"))
            .expect("a rider");
        assert_eq!(oxide_hour_logic::body::health(&list.objects[rider]), 100.0);

        let frame = ctx.frame;
        // The spin adds to the rates physics already had; `stopPhysically`
        // clears only acceleration and the 2D velocity.
        let physics = physics_module(list, bus);
        let ModuleState::Physics(p) = &list.objects[bus].modules[physics].state else {
            unreachable!("a physics module")
        };
        let before = [p.yaw_rate, p.pitch_rate, p.roll_rate];
        // Replay the logic random stream up to the spin:
        // `attemptDamage` crosses the yellow-damage threshold when the
        // undead body is clamped to one hit point; `beginByRoll` draws the
        // death roll; the start list's one-name pick and its default
        // `ON_GROUND_ALIGNED` angle draw; `aiIdle` draws its initial sleep
        // offset, and `privateIdle` idles the rider, which draws its own;
        // then `applyRandomRotation` draws the three modifiers.
        let mut expected = ctx.random.clone();
        let _yellow_damage = expected.inclusive_i32(0, 99);
        let _roll = expected.inclusive_i32(1, d.slow_death.probability_modifier.max(1));
        let _initial_ocl_pick = expected.inclusive_i32(0, 0);
        let _initial_ocl_angle = expected.real_f32(0.0, std::f32::consts::TAU);
        let _idle_offset = expected.inclusive_i32(0, 60);
        let _rider_idle_offset = expected.inclusive_i32(0, 60);
        let expected_rates = [
            before[0] + expected.inclusive_i32(-1, 1) as f32 * physics_data.shock_max_yaw,
            before[1] + expected.inclusive_i32(-1, 1) as f32 * physics_data.shock_max_pitch,
            before[2] + expected.inclusive_i32(-1, 1) as f32 * physics_data.shock_max_roll,
        ];
        attempt_damage(list, ctx, bus, &lethal()).unwrap();
        let state = *slow_state(list, bus);
        assert!(!state.battle_bus.is_real_death);
        assert!(state.battle_bus.is_in_first_death);
        assert_eq!(
            state.battle_bus.ground_check_frame,
            frame + 10,
            "GROUND_CHECK_DELAY"
        );
        assert_eq!(count(list, ctx, b"Debris"), 1);
        assert_eq!(oxide_hour_logic::body::health(&list.objects[rider]), 50.0);

        let module = physics_module(list, bus);
        let ModuleState::Physics(p) = &list.objects[bus].modules[module].state else {
            unreachable!("a physics module")
        };
        let scale = 1.0 - physics_data.shock_resistance.clamp(0.0, 1.0);
        assert!((p.accel[2] - d.throw_force * scale / physics_data.mass).abs() < 0.001);
        assert_eq!([p.vel[0], p.vel[1]], [0.0, 0.0]);
        assert_ne!(p.flags & oxide_hour_logic::physics::ALLOW_BOUNCE, 0);
        // `applyRandomRotation` draws one integer random in -1 to 1 per
        // axis (`GameLogicRandomValue`), so each rate is -max, 0 or +max
        // and the draws follow the roll and the initial list's pick.
        assert_eq!(
            [p.yaw_rate, p.pitch_rate, p.roll_rate],
            expected_rates,
            "rotation draw order"
        );
        for (i, (rate, max)) in [
            (p.yaw_rate, physics_data.shock_max_yaw),
            (p.pitch_rate, physics_data.shock_max_pitch),
            (p.roll_rate, physics_data.shock_max_roll),
        ]
        .into_iter()
        .enumerate()
        {
            let delta = rate - before[i];
            assert!(
                delta == -max || delta == 0.0 || delta == max,
                "{delta} is not -{max}, 0 or {max}"
            );
        }
    });
}

/// The fling turns the body with `physics->setAngles(orientation, 0, 0)`
/// (`ea-SlowDeathBehavior.cpp:308-309`), whose in-place pre-rotations
/// (`ea-PhysicsUpdate.cpp:1082-1093`) leave a negative zero in the z column
/// when the yaw faces backwards; `setOrientation`'s cross products would
/// not. The transform CRC sees it: in `05-01-50` a flung tunnel defender's
/// `-0` at row 1, column 2 is the frame-8199 difference.
#[test]
fn a_flung_body_is_turned_by_set_angles_with_its_signed_zeros() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let mut backwards = [false; 2];
        for i in 0..12 {
            let object = spawn(
                list,
                ctx,
                b"Flung",
                team,
                [100.0 + 10.0 * i as f32, 100.0, 0.0],
            );
            ctx.frame = 7 + i;
            attempt_damage(list, ctx, object, &lethal()).unwrap();
            let o = &list.objects[object];
            let r = o.rotation.expect("setAngles sets the whole transform");
            let (cos, sin) = (r[0][0], r[1][0]);
            let back = cos < 0.0;
            let z_column = |bits: u32| {
                if bits == 0x8000_0000 {
                    "-0"
                } else if bits == 0 {
                    "+0"
                } else {
                    "?"
                }
            };
            assert_eq!(
                (
                    z_column(r[0][2].to_bits()),
                    z_column(r[1][2].to_bits()),
                    r[2]
                ),
                (
                    if back && sin > 0.0 { "-0" } else { "+0" },
                    if back && sin < 0.0 { "-0" } else { "+0" },
                    [0.0, 0.0, 1.0]
                ),
                "yaw {}",
                o.orientation
            );
            if back {
                backwards[usize::from(sin > 0.0)] = true;
            }
        }
        assert_eq!(backwards, [true, true], "both backward quadrants are flung");
    });
}
