//! A turret attacking a fixed position: `TurretAI::setTurretTargetPosition`,
//! the `TARGET_POSITION` branch of `TurretAIAimTurretState::update` and
//! `AIAttackFireWeaponState` (TurretAI.cpp/AIStates.cpp), through the real
//! INI and object lifecycle.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::chase::ai_attack_position;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::capture::{is_undetected_defector, UNDETECTED_DEFECTOR};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiStateId, AttackStage, CommandSource, ModuleState, Turret, TurretState,
};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
Weapon TurretGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon BodyGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon SideGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon DelayedTurretGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
  PreAttackDelay = 3000
  PreAttackType = PER_SHOT
End
Object TurretTower
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      AllowsPitch = Yes
      FirePitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TurretGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Weapon PulseWeapon
  AttackRange = 15.0
  PrimaryDamage = 1.0
  PrimaryDamageRadius = 10.0
  DelayBetweenShots = 100
End
Object PulseTower
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      AllowsPitch = Yes
      FirePitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TurretGun
  End
  Behavior = FireWeaponUpdate ModuleTag_Pulse
    Weapon = PulseWeapon
    ExclusiveWeaponDelay = 1000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object LinkedTurret
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
    TurretsLinked = Yes
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      AllowsPitch = Yes
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
    AltTurret
      ControlledWeaponSlots = SECONDARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      AllowsPitch = Yes
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BodyGun
    Weapon = SECONDARY SideGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object LinkedDelayedTurret
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
    TurretsLinked = Yes
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
    AltTurret
      ControlledWeaponSlots = SECONDARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY DelayedTurretGun
    Weapon = SECONDARY DelayedTurretGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object SideTurret
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = SECONDARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      AllowsPitch = Yes
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BodyGun
    Weapon = SECONDARY SideGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    oxide_hour_logic::object::set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn machine(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiMachine {
    ai_state(list, object).machine.as_ref().expect("a machine")
}

fn attack_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AttackState {
    match &machine(list, object).state {
        AiStateId::Attack(state) => state,
        other => panic!("not an attack: {other:?}"),
    }
}

fn ai_state_mut(list: &mut ObjectList, object: usize) -> &mut oxide_hour_logic::module::AiState {
    let module = ai_module(list, object);
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn turret(list: &ObjectList, object: usize, slot: usize) -> Turret {
    ai_state(list, object).turrets[slot]
        .clone()
        .expect("a turret")
}

fn weapon_fired(list: &ObjectList, object: usize, slot: usize) -> bool {
    list.objects[object].weapon_set.weapons[slot]
        .as_ref()
        .is_some_and(|weapon| weapon.last_fire_frame != 0)
}

fn order_position_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    position: [f32; 3],
) {
    ai_attack_position(
        list,
        ctx,
        object,
        ai_module(list, object),
        position,
        60,
        CommandSource::Script,
    )
    .unwrap();
}

#[test]
fn a_turret_aims_at_a_position_and_fires_there() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"TurretTower", own, [100.0, 100.0, 0.0]);
        let goal = [160.0, 160.0, 60.0];
        order_position_attack(list, ctx, shooter, goal);
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        assert_eq!(machine(list, shooter).goal_position, goal);
        assert_eq!(attack_state(list, shooter).goal, INVALID_ID);
        // AIAttackApproachTargetState::onEnter and the position aim both
        // call setTurretTargetPosition; the turret is in Aim at the point.
        let t = turret(list, shooter, 0);
        assert!(t.has_target);
        assert_eq!(t.target, INVALID_ID);
        assert_eq!(t.state, TurretState::Aim);
        assert_ne!(
            list.objects[shooter].status & status_bit("IS_AIMING_WEAPON"),
            0
        );

        let mut saw_fire_state = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            saw_fire_state |= turret(list, shooter, 0).state == TurretState::Fire;
        }
        assert!(saw_fire_state, "the turret never entered its fire state");
        assert!(
            weapon_fired(list, shooter, 0),
            "the turret never fired at the position"
        );
        let t = turret(list, shooter, 0);
        assert!(t.has_target);
        assert_eq!(t.target, INVALID_ID);
        assert!(
            (t.angle - std::f32::consts::FRAC_PI_4).abs() < 0.02,
            "the turret should be at 45 degrees: {}",
            t.angle
        );
        // The goal is 56 above the model's centre (60 - height 8 / 2), 60
        // and 60 away: asin(56 / sqrt(60^2 + 60^2 + 56^2)).
        let expected_pitch = (56.0f32 / (60.0f32 * 60.0 + 60.0 * 60.0 + 56.0 * 56.0).sqrt()).asin();
        assert!(
            (t.pitch - expected_pitch).abs() < 0.02,
            "the turret pitch should be {expected_pitch}: {}",
            t.pitch
        );
        assert_eq!(attack_state(list, shooter).stage, AttackStage::Aim);
        assert_ne!(
            list.objects[shooter].status & status_bit("IS_AIMING_WEAPON"),
            0
        );
    });
}

#[test]
fn linked_turrets_all_take_the_position_and_fire_every_weapon_slot() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"LinkedTurret", own, [100.0, 100.0, 0.0]);
        let goal = [160.0, 160.0, 60.0];
        order_position_attack(list, ctx, shooter, goal);
        // The current weapon (PRIMARY) is on the first turret only, but a
        // linked turret takes the position too.
        for slot in 0..2 {
            let t = turret(list, shooter, slot);
            assert!(t.has_target, "turret {slot} has no position target");
            assert_eq!(t.target, INVALID_ID);
            assert_eq!(t.state, TurretState::Aim);
        }
        // The body never aims with a weapon on a turret.
        assert_eq!(attack_state(list, shooter).stage, AttackStage::Aim);
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
        }
        // AIAttackFireWeaponState's linked branch fires every weapon slot
        // at the goal position.
        for slot in 0..2 {
            assert!(
                weapon_fired(list, shooter, slot),
                "linked weapon slot {slot} did not fire"
            );
        }
        for slot in 0..2 {
            let t = turret(list, shooter, slot);
            assert!(t.has_target);
            assert_eq!(t.target, INVALID_ID);
        }
    });
}

#[test]
fn an_unlinked_turret_without_the_current_weapon_leaves_the_body_aim_and_fire() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"SideTurret", own, [100.0, 100.0, 0.0]);
        // The body faces the position directly, so its aim succeeds at once.
        let goal = [200.0, 100.0, 0.0];
        order_position_attack(list, ctx, shooter, goal);
        // The current (PRIMARY) weapon is not on the SECONDARY turret, so
        // the turret was not given the position and the body aims.
        let t = turret(list, shooter, 0);
        assert!(!t.has_target);
        assert_eq!(t.state, TurretState::Idle);
        assert_eq!(attack_state(list, shooter).stage, AttackStage::Aim);
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            // Its idle scan may cycle through IdleScan/Hold/Recenter, but it
            // never takes the body's position as a turret target.
            assert!(!turret(list, shooter, 0).has_target);
        }
        assert!(
            weapon_fired(list, shooter, 0),
            "the body's current weapon did not fire at the position"
        );
        assert!(
            !weapon_fired(list, shooter, 1),
            "a weapon only on the turret fired from the body's position form"
        );
        let t = turret(list, shooter, 0);
        assert!(!t.has_target);
        assert_eq!(t.target, INVALID_ID);
    });
}

#[test]
fn linked_position_fire_does_not_give_away_an_undetected_defector() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"LinkedDelayedTurret", own, [100.0, 100.0, 0.0]);
        let goal = [160.0, 100.0, 0.0];
        order_position_attack(list, ctx, shooter, goal);
        // Enter the fire state and arm the stock 3000 ms pre-attack. The
        // fire state stays active while it waits, so this shot does not
        // re-enter and clear the defector first.
        let mut pre_attack = false;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if list.objects[shooter].weapon_set.weapons[0]
                .as_ref()
                .is_some_and(|weapon| weapon.pre_attack_finished_frame != 0)
            {
                pre_attack = true;
                break;
            }
        }
        assert!(pre_attack, "the linked turret never started its pre-attack");
        list.objects[shooter].status |= UNDETECTED_DEFECTOR;
        let detection_end = ctx.frame.wrapping_add(500);
        list.objects[shooter].defection_detection_end = detection_end;
        assert!(is_undetected_defector(list, shooter));
        let mut fired = false;
        for _ in 0..200 {
            update_objects(list, ctx).unwrap();
            if weapon_fired(list, shooter, 0) || weapon_fired(list, shooter, 1) {
                fired = true;
                break;
            }
        }
        assert!(fired, "the linked turrets never fired at the position");
        // `Weapon::fireWeapon` does not go through `Object::fireCurrentWeapon`
        // in the original's linked branch, so the defector stays hidden.
        assert!(
            is_undetected_defector(list, shooter),
            "linked position fire cleared UNDETECTED_DEFECTOR"
        );
        assert_eq!(
            list.objects[shooter].defection_detection_end, detection_end,
            "linked position fire cleared the defector's timer"
        );
    });
}

/// `AIAttackFireWeaponState::update` with an object target whose machine
/// goal object has been cleared (`fire_weapon`'s
/// `getMachine()->setGoalObject(getAI()->getCurrentVictim())`) must fail and
/// re-aim, not fall into the position-fire branch at the movement goal.
/// This is the 366648 frame-3175 shape: a technical's turret kept an object
/// target while the AI had no current victim, and its fire state still
/// pointed at the object kind, then fired at the move goal.
#[test]
fn a_cleared_turret_object_target_does_not_become_a_position_shot() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"TurretTower", own, [100.0, 100.0, 0.0]);
        let goal = [200.0, 100.0, 0.0];
        {
            let ai = ai_state_mut(list, shooter);
            let machine = ai.machine.as_mut().expect("a machine");
            machine.goal_object = INVALID_ID;
            machine.goal_position = goal;
            ai.current_victim = INVALID_ID;
            let t = ai.turrets[0].as_mut().expect("a turret");
            // An object target (`m_target == TARGET_OBJECT`) whose machine
            // goal object is NULL, as the fire state leaves it after a shot
            // when the AI's current victim is NULL.
            t.has_target = true;
            t.target_is_position = false;
            t.target = INVALID_ID;
            t.state = TurretState::Fire;
            t.sleep_until = 0;
        }
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert_eq!(
            list.objects[shooter].weapon_set.weapons[0]
                .as_ref()
                .expect("a weapon")
                .last_fire_frame,
            0,
            "a cleared object target fired at the machine goal position"
        );
        assert!(
            !turret(list, shooter, 0).target_is_position,
            "the cleared object target turned into the move goal"
        );
    });
}

/// `TurretAIAimTurretState::update` checks its target with
/// `ATTACK_CONTINUED_TARGET_FORCED` when the turret was given it by a
/// forced attack (`setTurretTargetObject(tur, victim, m_isForceAttacking)`,
/// `reference/ea-TurretAI.cpp:1004-1008`), so a player's force-attack on a
/// friendly unit holds; an ordinary attack order on it does not get past
/// the relationship test. Retail Golden replay, frame 17791: a player
/// force-attacked his own Quad Cannon 2747 and Quad Cannon 2800's turret
/// opened fire two frames later.
#[test]
fn a_turret_fires_on_a_friend_it_is_forced_to_attack() {
    use oxide_hour_logic::ai::attack::ai_force_attack_object_with_max_shots;
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"TurretTower", own, [100.0, 100.0, 0.0]);
        let friend = spawn(list, ctx, b"TurretTower", own, [150.0, 100.0, 0.0]);
        let module = ai_module(list, shooter);
        ai_force_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            module,
            friend,
            i32::MAX,
            CommandSource::Player,
        )
        .unwrap();
        let t = turret(list, shooter, 0);
        assert_eq!(t.target, list.objects[friend].id);
        assert!(t.force_attacking);

        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
        }
        assert!(
            weapon_fired(list, shooter, 0),
            "the turret dropped the friend it was forced to attack"
        );
    });
}

/// `FireWeaponUpdate::isOkayToFire`: a module with an
/// `ExclusiveWeaponDelay` holds its fire until that long after the latest
/// shot of any weapon in the object's own set (`getLastShotFiredFrame`,
/// `reference/ea-FireWeaponUpdate.cpp:129-131`). Retail 12-11-35: an ECM
/// Tank whose disabler last fired at frame 21805 pulsed its missile jammer
/// from 21835 on, every 20 frames, so at 23275; without the wait the pulses
/// kept another phase and one jammed a missile at 23273.
#[test]
fn a_fire_weapon_update_waits_after_the_objects_own_shot() {
    fn pulse_frame(list: &ObjectList, object: usize) -> u32 {
        list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::FireWeapon {
                    weapon: Some(weapon),
                    ..
                } => Some(weapon.last_fire_frame),
                _ => None,
            })
            .expect("a FireWeaponUpdate")
    }
    fn gun_frame(list: &ObjectList, object: usize) -> u32 {
        list.objects[object].weapon_set.weapons[0]
            .as_ref()
            .expect("a gun")
            .last_fire_frame
    }
    with_game(|list, ctx, own| {
        let tower = spawn(list, ctx, b"PulseTower", own, [100.0, 100.0, 0.0]);
        // No shot counts as one at frame 0, so the first pulse is at 30.
        for _ in 0..40 {
            update_objects(list, ctx).unwrap();
        }
        assert!(
            pulse_frame(list, tower) >= 30,
            "left alone, it pulses from frame 30: {}",
            pulse_frame(list, tower)
        );

        order_position_attack(list, ctx, tower, [160.0, 100.0, 0.0]);
        let mut pulses_after_the_gun = 0;
        for _ in 0..400 {
            let before = pulse_frame(list, tower);
            update_objects(list, ctx).unwrap();
            let (pulse, gun) = (pulse_frame(list, tower), gun_frame(list, tower));
            if pulse != before && gun != 0 {
                assert!(
                    pulse >= gun + 30,
                    "a pulse at {pulse}, {} frames after the gun's shot at {gun}",
                    pulse - gun
                );
                pulses_after_the_gun += 1;
            }
        }
        assert_ne!(gun_frame(list, tower), 0, "the gun fired");
        assert_ne!(pulses_after_the_gun, 0, "the pulses came back");
    });
}
