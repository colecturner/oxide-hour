//! Attacking a fixed position and a victim lost after its attack path was
//! queued (`AIUpdateInterface::privateAttackPosition`, `computeAttackPath`
//! and `AIAttackApproachTargetState`, AIUpdate.cpp/AIStates.cpp).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiStateId, AttackStage, CommandSource, ModuleState, Turret, TurretState,
};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::pathfind::PATHFIND_CELL_SIZE_F;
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
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon ContactBomb
  AttackRange = 5.0
  PrimaryDamage = 100.0
  DelayBetweenShots = 30
  DamageType = EXPLOSION
  DeathType = EXPLODED
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object TurretShooter
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 60
      TurretPitchRate = 60
      AllowsPitch = Yes
      NaturalTurretPitch = 0
      NaturalTurretAngle = 0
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
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Bomber
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ContactBomb
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Tower
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Victim
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Sapper
  KindOf = INFANTRY
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ContactBomb
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object SapperCarrier
  KindOf = VEHICLE TRANSPORT
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 8
  GeometryHeight = 4
End
Object Hall
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 10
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, own, theirs);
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
    iron_dunes_logic::object::set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.machine.as_ref().expect("a machine"),
        _ => unreachable!("an AI module"),
    }
}

fn attack_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AttackState {
    match &machine(list, object).state {
        AiStateId::Attack(state) => state,
        other => panic!("not an attack: {other:?}"),
    }
}

fn ai_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn turret(list: &ObjectList, object: usize, slot: usize) -> Turret {
    ai_state(list, object).turrets[slot]
        .clone()
        .expect("a turret")
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    (dx * dx + dy * dy).sqrt()
}

#[test]
fn a_fixed_position_range_attack_asks_for_an_attack_path_to_the_position() {
    with_game(|list, ctx, own, _theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let module = ai_module(list, shooter);
        let position = [300.0, 0.0, 0.0];
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            position,
            60,
            CommandSource::Script,
        )
        .unwrap();
        // privateAttackPosition sets the goal position, clears the goal
        // object and enters AI_ATTACK_POSITION; the approach state asks the
        // pathfinder for an attack path to that position.
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        assert_eq!(machine(list, shooter).goal_position, position);
        let attack = attack_state(list, shooter);
        assert_eq!(attack.goal, INVALID_ID);
        assert_eq!(attack.stage, AttackStage::Approach);
        assert_eq!(attack.approach_move.goal_position, position);
        let ai = ai_state(list, shooter);
        assert_eq!(ai.requested_victim, INVALID_ID);
        assert_eq!(ai.requested_destination, position);
        assert!(ai.is_attack_path);
        assert!(ai.waiting_for_path);
    });
}

#[test]
fn a_contact_weapon_attack_on_a_position_inside_a_building_moves_to_a_pathable_point() {
    with_game(|list, ctx, own, theirs| {
        let bomber = spawn(list, ctx, b"Bomber", own, [100.0, 100.0, 0.0]);
        let _hall = spawn(list, ctx, b"Hall", theirs, [300.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        let requested = [300.0, 100.0, 0.0];
        let module = ai_module(list, bomber);
        ai_attack_position(
            list,
            ctx,
            bomber,
            module,
            requested,
            60,
            CommandSource::Script,
        )
        .unwrap();
        let goal = machine(list, bomber).goal_position;
        let delta = distance(goal, requested);
        assert!(delta > 0.0, "the point inside the hall was not pathable");
        assert!(
            delta <= 100.0,
            "findPositionAround's maximum radius is 100: {delta}"
        );
        assert_eq!(attack_state(list, bomber).approach_move.goal_position, goal);
        // The path is made on the next frame; the attack's position states
        // are not driven by the ordinary dispatch yet, but the queued
        // contact path itself must settle without an Unsupported.
        update_objects(list, ctx).unwrap();
        let path = ai_state(list, bomber).path.as_ref().expect("a path");
        let last = path.nodes[path.last().expect("a node")].position;
        assert!(distance(last, goal) <= PATHFIND_CELL_SIZE_F * 2.0);
        assert_eq!(ai_state(list, bomber).ignore_obstacle, INVALID_ID);
    });
}

#[test]
fn a_victim_lost_after_its_attack_path_was_queued_ends_the_attack() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [400.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            module,
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        // Out of range and immobile: the attack is in its approach and has
        // asked the pathfinder for a path to the victim.
        assert_eq!(attack_state(list, shooter).stage, AttackStage::Approach);
        assert!(ai_state(list, shooter).waiting_for_path);
        destroy_object(list, ctx, victim).unwrap();
        // The destroy list is processed after the frame's AI, as in the
        // original, so the attack first sees its victim still on the map.
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_state(list, shooter).stage, AttackStage::Approach);
        // With the victim gone, EA's isGoalObjectDestroyed ends the attack;
        // no pursue or approach state remains and the machine is idle.
        update_objects(list, ctx).unwrap();
        assert!(matches!(machine(list, shooter).state, AiStateId::Idle));
        assert_eq!(ai_state(list, shooter).current_victim, INVALID_ID);
    });
}

#[test]
fn an_immobile_unit_told_to_attack_a_position_stays_idle() {
    with_game(|list, ctx, own, _theirs| {
        let tower = spawn(list, ctx, b"Tower", own, [100.0, 100.0, 0.0]);
        let module = ai_module(list, tower);
        ai_attack_position(
            list,
            ctx,
            tower,
            module,
            [300.0, 100.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        // AIAttackApproachTargetState::computePath fails for an immobile
        // unit instead of erroring; the attack machine ends idle.
        assert!(matches!(machine(list, tower).state, AiStateId::Idle));
        update_objects(list, ctx).unwrap();
        assert!(matches!(machine(list, tower).state, AiStateId::Idle));
    });
}

#[test]
fn a_turreted_units_position_attack_aims_its_turret_and_fires() {
    with_game(|list, ctx, own, _theirs| {
        let shooter = spawn(list, ctx, b"TurretShooter", own, [100.0, 100.0, 0.0]);
        // The point is inside the gun's range, so the attack machine stays
        // in its default aim state and the turret fires at it.
        let target = [160.0, 100.0, 0.0];
        ai_attack_position(
            list,
            ctx,
            shooter,
            ai_module(list, shooter),
            target,
            60,
            CommandSource::Script,
        )
        .unwrap();
        // `AttackStateMachine` starts in `AIM_AT_TARGET`; the turret takes
        // the position at once (`setTurretTargetPosition`).
        let attack = attack_state(list, shooter);
        assert_eq!(attack.stage, AttackStage::Aim);
        assert_eq!(attack.goal, INVALID_ID);
        assert!(!attack.approach_move.waiting_for_path);
        assert_eq!(machine(list, shooter).goal_position, target);
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        let t = turret(list, shooter, 0);
        assert!(t.has_target);
        assert_eq!(t.target, INVALID_ID);
        assert_eq!(t.state, TurretState::Aim);

        // The turret's own aim and fire states shoot at the position.
        let mut saw_fire_state = false;
        let mut fired = false;
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            saw_fire_state |= turret(list, shooter, 0).state == TurretState::Fire;
            let weapon = list.objects[shooter].weapon_set.weapons[0]
                .as_ref()
                .expect("the current weapon");
            if weapon.last_fire_frame != 0 {
                fired = true;
                break;
            }
        }
        assert!(saw_fire_state, "the turret never entered its fire state");
        assert!(fired, "the turret never fired at the position");
        let t = turret(list, shooter, 0);
        assert!(t.has_target);
        assert_eq!(t.target, INVALID_ID);
    });
}

/// The rider goes straight into the transport's list, as a test of the
/// aim alone needs no entering.
fn contain_rider(list: &mut ObjectList, container: usize, rider: usize) {
    for module in &mut list.objects[container].modules {
        if let ModuleState::Transport(contain) = &mut module.state {
            contain.contained.push(rider);
        }
    }
    list.set_contained_by(rider, Some(container));
}

/// `AIAttackAimAtTargetState::onEnter` asks an enclosing container for a
/// rider's range (`reference/community-AIStates.cpp:4953-4987`), and the
/// base `OpenContain::attemptBestFirePointPosition` answers no, so a contact
/// weapon inside a transport keeps aiming at a position under itself
/// instead of firing. ShockWave's toxin terrorist carries a
/// `FundamentalistDummy1` whose `OCLUpdate` attacks its own position with a
/// pre-attack weapon: crafted sw14 z2 frame 9632 had the port start that
/// pre-attack (and the leech range) where the oracle kept aiming.
#[test]
fn a_transport_riders_contact_attack_on_a_position_keeps_aiming() {
    with_game(|list, ctx, own, _theirs| {
        let carrier = spawn(list, ctx, b"SapperCarrier", own, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Sapper", own, [100.0, 100.0, 0.0]);
        let free = spawn(list, ctx, b"Sapper", own, [300.0, 100.0, 0.0]);
        contain_rider(list, carrier, rider);
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        for object in [rider, free] {
            let at = list.objects[object].position;
            let module = ai_module(list, object);
            ai_attack_position(list, ctx, object, module, at, 1, CommandSource::Ai).unwrap();
        }
        // The free sapper is in range and its aim succeeds into the fire
        // state; the rider's container says it is not, so it aims.
        assert_eq!(attack_state(list, free).stage, AttackStage::Fire);
        assert_eq!(attack_state(list, rider).stage, AttackStage::Aim);
    });
}
